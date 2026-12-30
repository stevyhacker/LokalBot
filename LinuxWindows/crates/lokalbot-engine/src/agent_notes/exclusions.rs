use crate::coding_agents::text;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exclusions {
    folders: Vec<String>,
    home: Option<String>,
}

impl Exclusions {
    pub fn new(rules: &[String], home: Option<&str>) -> Self {
        let folders = rules
            .iter()
            .map(|rule| text::standardized_path(rule.trim(), home))
            .filter(|folder| !folder.is_empty() && folder != "/")
            .collect();
        Self {
            folders,
            home: home.map(str::to_string),
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    pub fn excludes_working_directory(&self, working_directory: Option<&str>) -> bool {
        if self.folders.is_empty() {
            return false;
        }
        let Some(directory) = working_directory else {
            return true;
        };
        let path = text::standardized_path(directory.trim(), self.home.as_deref());
        if path.is_empty() {
            return true;
        }
        self.folders
            .iter()
            .any(|folder| text::is_inside(&path, folder))
    }

    pub fn excludes_claude_project(&self, slug: &str) -> bool {
        self.folders.iter().any(|folder| {
            let excluded = claude_project_slug(folder);
            let (slug, excluded) = if text::is_windows_path(folder) {
                (slug.to_ascii_lowercase(), excluded.to_ascii_lowercase())
            } else {
                (slug.to_string(), excluded)
            };
            slug.strip_prefix(&excluded)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
    }

    pub fn mentions_excluded_folder(&self, text: &str) -> bool {
        self.folders.iter().any(|folder| {
            if !text::is_windows_path(folder) {
                return mentions(text, folder);
            }
            let lowered = text.to_ascii_lowercase();
            let folder = folder.to_ascii_lowercase();
            mentions(&lowered, &folder) || mentions(&lowered, &folder.replace('/', "\\"))
        })
    }
}

fn ends_with_path_segment(prefix: &str) -> bool {
    let mut chars = prefix.chars();
    match chars.next_back() {
        Some(ch) if ch.is_alphanumeric() || ch == '_' => true,
        Some('-') => chars
            .next_back()
            .is_some_and(|before| before.is_alphanumeric() || before == '_'),
        _ => false,
    }
}

fn is_uri_scheme_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.')
}

fn is_uri_authority_char(ch: char) -> bool {
    ch.is_alphanumeric()
        || matches!(
            ch,
            '-' | '.' | '_' | '~' | ':' | '@' | '%' | '+' | '[' | ']'
        )
}

fn ends_with_uri_scheme_authority(prefix: &str) -> bool {
    let Some((before_sep, authority)) = prefix.rsplit_once("://") else {
        return false;
    };
    if !authority.chars().all(is_uri_authority_char) {
        return false;
    }
    let scheme = match before_sep
        .char_indices()
        .rfind(|(_, ch)| !is_uri_scheme_char(*ch))
    {
        Some((idx, ch)) => &before_sep[idx + ch.len_utf8()..],
        None => before_sep,
    };
    !scheme.is_empty() && scheme.as_bytes()[0].is_ascii_alphabetic()
}

fn has_leading_boundary(before: &str, folder: &str) -> bool {
    if before.is_empty() {
        return true;
    }
    if folder.starts_with('/') {
        let trimmed = before.trim_end_matches('/');
        if !ends_with_path_segment(trimmed) {
            return true;
        }
        return ends_with_uri_scheme_authority(trimmed);
    }
    if text::is_windows_path(folder) {
        let trimmed = before.trim_end_matches(['/', '\\']);
        if !ends_with_path_segment(trimmed) {
            return true;
        }
        return trimmed.len() != before.len() && ends_with_uri_scheme_authority(trimmed);
    }
    !ends_with_path_segment(before)
}

fn mentions(text: &str, folder: &str) -> bool {
    if folder.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(found) = text[from..].find(folder) {
        let start = from + found;
        let end = start + folder.len();
        let mut rest = text[end..].chars();
        let continues_name = match rest.next() {
            None => false,
            Some('.') => rest.next().is_some_and(char::is_alphanumeric),
            Some(next) => next.is_alphanumeric() || next == '-' || next == '_',
        };
        if !continues_name && has_leading_boundary(&text[..start], folder) {
            return true;
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

pub fn claude_project_slug(path: &str) -> String {
    path.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excluding(folders: &[&str]) -> Exclusions {
        let rules: Vec<String> = folders.iter().map(|folder| folder.to_string()).collect();
        Exclusions::new(&rules, Some("/Users/me"))
    }

    #[test]
    fn folder_mentions_match_the_folder_and_its_contents_but_not_siblings() {
        let exclusions = excluding(&["/Users/me/GitHub/app/"]);

        assert!(exclusions.mentions_excluded_folder("Task Group: /Users/me/GitHub/app release"));
        assert!(exclusions.mentions_excluded_folder("/Users/me/GitHub/app/tools"));
        assert!(exclusions.mentions_excluded_folder("worked in /Users/me/GitHub/app."));
        assert!(!exclusions.mentions_excluded_folder("/Users/me/GitHub/app-old"));
        assert!(!exclusions.mentions_excluded_folder("/Users/me/GitHub/app.bak"));
        assert!(exclusions.excludes_working_directory(Some("/Users/me/GitHub/app/x")));
        assert!(!exclusions.excludes_working_directory(Some("/Users/me/GitHub/application")));
        assert!(exclusions.excludes_working_directory(None));
        assert!(exclusions.excludes_working_directory(Some("  ")));
        assert!(!excluding(&[]).excludes_working_directory(None));
        assert!(
            excluding(&["~/GitHub/secret"]).excludes_working_directory(Some("~/GitHub/secret/sub"))
        );
        assert!(excluding(&["/", "  "]).is_empty());
    }

    #[test]
    fn a_home_relative_rule_covers_the_folder_under_home() {
        let exclusions = excluding(&[" ~/Secret "]);
        assert!(exclusions.excludes_working_directory(Some("/Users/me/Secret/plans")));
        assert!(exclusions.excludes_claude_project("-Users-me-Secret"));
        assert!(exclusions.excludes_claude_project("-Users-me-Secret-plans"));
        assert!(!exclusions.excludes_claude_project("-Users-me-Secrets"));
        assert!(!exclusions.excludes_claude_project("-Users-me-Open"));
    }

    #[test]
    fn windows_folders_match_either_separator_and_any_case() {
        assert_eq!(
            claude_project_slug(r"C:\Users\me\Code\app"),
            "C--Users-me-Code-app"
        );
        assert_eq!(
            claude_project_slug("/Users/me/GitHub/app"),
            "-Users-me-GitHub-app"
        );
        assert_eq!(claude_project_slug("/home/mé/app_1"), "-home-m--app-1");

        let rules = vec![r"C:\Users\me\Code\secret".to_string()];
        let exclusions = Exclusions::new(&rules, Some(r"C:\Users\me"));
        assert!(exclusions.excludes_working_directory(Some(r"c:\users\me\code\secret\tools")));
        assert!(!exclusions.excludes_working_directory(Some(r"C:\Users\me\Code\secrets")));
        assert!(exclusions.excludes_claude_project("C--Users-me-Code-secret"));
        assert!(exclusions.excludes_claude_project("c--Users-me-Code-secret-tools"));
        assert!(!exclusions.excludes_claude_project("C--Users-me-Code-open"));
        assert!(exclusions.mentions_excluded_folder(r"Task Group: C:\Users\me\Code\secret builds"));
        assert!(exclusions.mentions_excluded_folder("C:/Users/me/Code/secret/tools"));
        assert!(!exclusions.mentions_excluded_folder(r"C:\Users\me\Code\secret-old"));

        let home_rule = Exclusions::new(&[r"~\Code\secret".to_string()], Some(r"C:\Users\me"));
        assert!(home_rule.excludes_working_directory(Some(r"C:\Users\me\Code\secret")));
    }

    #[test]
    fn folder_mentions_require_a_leading_boundary_while_allowing_uris_and_delimiters() {
        let unix = excluding(&["/home/me/secret"]);
        assert!(!unix.mentions_excluded_folder("See /mnt/archive/home/me/secret/config"));
        assert!(!unix.mentions_excluded_folder("archive/home/me/secret"));
        assert!(!unix.mentions_excluded_folder("archive-/home/me/secret"));
        assert!(!unix.mentions_excluded_folder("See /mnt/archive//home/me/secret/config"));
        assert!(!unix.mentions_excluded_folder("vscode://file/mnt/archive/home/me/secret"));
        assert!(!unix.mentions_excluded_folder("file:///mnt/archive/home/me/secret"));
        assert!(unix.mentions_excluded_folder("/home/me/secret/config"));
        assert!(unix.mentions_excluded_folder("file:///home/me/secret/x"));
        assert!(unix.mentions_excluded_folder("file://localhost/home/me/secret/x"));
        assert!(unix.mentions_excluded_folder("vscode://file/home/me/secret"));
        assert!(unix.mentions_excluded_folder("vscode-remote://ssh-remote+box/home/me/secret"));
        assert!(unix.mentions_excluded_folder("See “vscode://file/home/me/secret”"));
        assert!(unix.mentions_excluded_folder("dir=/home/me/secret"));
        assert!(unix.mentions_excluded_folder("PATH=/usr/bin:/home/me/secret"));
        assert!(unix.mentions_excluded_folder("(\"/home/me/secret\")"));
        assert!(unix.mentions_excluded_folder("-/home/me/secret"));
        assert!(unix.mentions_excluded_folder("/mnt/../home/me/secret"));
        assert!(
            unix.mentions_excluded_folder("See /mnt/archive/home/me/secret and /home/me/secret")
        );

        let windows = Exclusions::new(&[r"C:\secret".to_string()], Some(r"C:\Users\me"));
        assert!(!windows.mentions_excluded_folder(r"xc:\secret\config"));
        assert!(!windows.mentions_excluded_folder("abc:/secret/config"));
        assert!(!windows.mentions_excluded_folder(r"D:\archive\C:\secret"));
        assert!(!windows.mentions_excluded_folder("/mnt/archive/c:/secret"));
        assert!(!windows.mentions_excluded_folder("vscode://fileC:/secret"));
        assert!(windows.mentions_excluded_folder(r"C:\secret\config"));
        assert!(windows.mentions_excluded_folder(r"See C:\secret\config"));
        assert!(windows.mentions_excluded_folder(r"path=C:\secret"));
        assert!(windows.mentions_excluded_folder(r"foo;C:\secret"));
        assert!(windows.mentions_excluded_folder("file:///C:/secret/x"));
        assert!(windows.mentions_excluded_folder("vscode://file/C:/secret"));
        assert!(windows.mentions_excluded_folder(r"\\?\C:\secret\config"));
        assert!(windows.mentions_excluded_folder(r"\\.\C:\secret\config"));
    }
}
