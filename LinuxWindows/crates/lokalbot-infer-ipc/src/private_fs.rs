use std::path::Path;

const LEGACY_MAX_PATH: usize = 248;
const SEP: u16 = b'\\' as u16;
const ALT_SEP: u16 = b'/' as u16;
const COLON: u16 = b':' as u16;
const QUERY: u16 = b'?' as u16;
const DOT: u16 = b'.' as u16;
const VERBATIM_PREFIX: [u16; 4] = [SEP, SEP, QUERY, SEP];
const NT_PREFIX: [u16; 4] = [SEP, QUERY, QUERY, SEP];
const UNC_PREFIX: [u16; 8] = [
    SEP,
    SEP,
    QUERY,
    SEP,
    b'U' as u16,
    b'N' as u16,
    b'C' as u16,
    SEP,
];
const FILE_PERSISTENT_ACLS: u32 = 0x0000_0008;

fn is_separator(unit: u16) -> bool {
    unit == SEP || unit == ALT_SEP
}

fn normalized_components(rest: &[u16], fixed: usize) -> Option<Vec<&[u16]>> {
    let mut components: Vec<&[u16]> = Vec::new();
    for component in rest.split(|unit| is_separator(*unit)) {
        match component {
            [] | [DOT] if components.len() >= fixed => {}
            [DOT, DOT] if components.len() >= fixed => {
                if components.len() > fixed {
                    components.pop();
                }
            }
            [] | [DOT] | [DOT, DOT] => return None,
            _ => components.push(component),
        }
    }
    (components.len() >= fixed).then_some(components)
}

fn joined(prefix: &[u16], root: &[u16], components: &[&[u16]]) -> Vec<u16> {
    let mut out = Vec::with_capacity(prefix.len() + root.len() + components.len() * 16);
    out.extend_from_slice(prefix);
    out.extend_from_slice(root);
    for (index, component) in components.iter().enumerate() {
        if index > 0 {
            out.push(SEP);
        }
        out.extend_from_slice(component);
    }
    out
}

pub fn extended_length_path(absolute: &[u16]) -> Vec<u16> {
    if absolute.len() + 1 < LEGACY_MAX_PATH
        || absolute.starts_with(&VERBATIM_PREFIX)
        || absolute.starts_with(&NT_PREFIX)
    {
        return absolute.to_vec();
    }
    match absolute {
        [drive, COLON, separator, rest @ ..]
            if is_separator(*separator)
                && u8::try_from(*drive).is_ok_and(|d| d.is_ascii_alphabetic()) =>
        {
            match normalized_components(rest, 0) {
                Some(components) => joined(&VERBATIM_PREFIX, &[*drive, COLON, SEP], &components),
                None => absolute.to_vec(),
            }
        }
        [first, second, DOT, third, ..]
            if is_separator(*first) && is_separator(*second) && is_separator(*third) =>
        {
            absolute.to_vec()
        }
        [first, second, rest @ ..] if is_separator(*first) && is_separator(*second) => {
            match normalized_components(rest, 2) {
                Some(components) => joined(&UNC_PREFIX, &[], &components),
                None => absolute.to_vec(),
            }
        }
        _ => absolute.to_vec(),
    }
}

pub fn check_volume_keeps_permissions(file_system_flags: u32, path: &Path) -> std::io::Result<()> {
    if file_system_flags & FILE_PERSISTENT_ACLS != 0 {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        format!(
            "{} is on a drive that can't keep files private (such as FAT or exFAT), so LokalBot won't store a secret there",
            path.display()
        ),
    ))
}

#[cfg(windows)]
pub fn win32_path(path: &Path) -> std::io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt as _;
    let absolute = std::path::absolute(path)?;
    let wide: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    let mut converted = extended_length_path(&wide);
    converted.push(0);
    Ok(converted)
}

#[cfg(windows)]
pub fn require_persistent_acls(file: &std::fs::File, path: &Path) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
    let mut flags = 0u32;
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut flags,
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    check_volume_keeps_permissions(flags, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn text(units: &[u16]) -> String {
        String::from_utf16(units).unwrap()
    }

    fn long_tail() -> String {
        (0..12)
            .map(|i| format!("folder-{i:02}-abcdefghijklmnop"))
            .collect::<Vec<_>>()
            .join("\\")
    }

    #[test]
    fn short_paths_are_left_alone() {
        for path in [
            "C:\\Users\\me\\LokalBot\\control\\agent-wake",
            "\\\\server\\share\\LokalBot",
            "relative\\path",
        ] {
            assert_eq!(text(&extended_length_path(&wide(path))), path);
        }
    }

    #[test]
    fn long_drive_paths_gain_the_verbatim_prefix_and_are_normalized() {
        let tail = long_tail();
        let input =
            format!("C:\\Users\\me/./LokalBot\\control\\..\\control\\{tail}\\.agent-wake.tmp");
        assert!(input.encode_utf16().count() >= 260);
        let converted = text(&extended_length_path(&wide(&input)));
        assert_eq!(
            converted,
            format!("\\\\?\\C:\\Users\\me\\LokalBot\\control\\{tail}\\.agent-wake.tmp")
        );
    }

    #[test]
    fn long_unc_paths_use_the_unc_verbatim_form_without_escaping_the_share() {
        let tail = long_tail();
        let input = format!("\\\\server\\share\\..\\LokalBot\\{tail}\\marker.json");
        let converted = text(&extended_length_path(&wide(&input)));
        assert_eq!(
            converted,
            format!("\\\\?\\UNC\\server\\share\\LokalBot\\{tail}\\marker.json")
        );
    }

    #[test]
    fn verbatim_device_and_malformed_long_paths_are_unchanged() {
        let tail = long_tail();
        for input in [
            format!("\\\\?\\C:\\{tail}\\x"),
            format!("\\??\\C:\\{tail}\\x"),
            format!("\\\\.\\C:\\{tail}\\x"),
            format!("\\\\server\\..\\{tail}\\x"),
            format!("relative\\{tail}\\x"),
        ] {
            assert_eq!(text(&extended_length_path(&wide(&input))), input);
        }
    }

    #[test]
    fn volumes_without_persistent_acls_are_refused() {
        let path = Path::new("E:\\LokalBot\\llama-server.token");
        assert!(check_volume_keeps_permissions(FILE_PERSISTENT_ACLS | 0x2, path).is_ok());
        let refused = check_volume_keeps_permissions(0x2, path).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
        assert!(refused.to_string().contains("can't keep files private"));
    }
}
