use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Accessibility::IUIAutomationElement;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, ES_READONLY, GA_ROOT, GWL_STYLE, GetAncestor, GetClassNameW, GetWindowLongW,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETTEXT, WM_GETTEXTLENGTH,
};

use crate::shadow::{Commit, Issue, Outcome, Result, Selection};

#[derive(PartialEq)]
pub(super) struct Editor {
    hwnd: usize,
    content: Vec<u16>,
    start: usize,
    end: usize,
    rich: bool,
}

fn message(handle: HWND, id: u32, w: usize, l: isize) -> Result<usize> {
    let mut value = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            handle,
            id,
            WPARAM(w),
            LPARAM(l),
            SMTO_ABORTIFHUNG,
            180,
            Some(&mut value),
        )
    };
    if sent.0 == 0 {
        return Err(Issue::Unavailable);
    }
    Ok(value)
}

fn units(text: &str, rich: bool) -> Vec<u16> {
    if rich {
        text.replace("\r\n", "\r")
            .replace('\n', "\r")
            .encode_utf16()
            .collect()
    } else {
        text.encode_utf16().collect()
    }
}

fn valid_caret(content: &[u16], caret: usize) -> bool {
    if caret == 0 || caret == content.len() {
        return true;
    }
    caret < content.len()
        && !matches!(content[caret], 0xdc00..=0xdfff)
        && !(content[caret - 1] == 13 && content[caret] == 10)
}

impl Editor {
    pub(super) fn can_insert(&self) -> bool {
        self.start == self.end && valid_caret(&self.content, self.start)
    }

    pub(super) fn read(root: HWND, field: &IUIAutomationElement) -> Result<Self> {
        let handle = unsafe { field.CurrentNativeWindowHandle()? };
        if handle.is_invalid() || unsafe { GetAncestor(handle, GA_ROOT) } != root {
            return Err(Issue::Changed);
        }
        let mut class = [0; 128];
        let size = unsafe { GetClassNameW(handle, &mut class) };
        let class = String::from_utf16_lossy(&class[..size.max(0) as usize]).to_ascii_lowercase();
        let style = unsafe { GetWindowLongW(handle, GWL_STYLE) };
        if !matches!(class.as_str(), "edit" | "richeditd2dpt" | "richedit50w")
            || style == 0
            || style & (ES_PASSWORD | ES_READONLY) != 0
        {
            return Err(Issue::Private);
        }
        let count = message(handle, WM_GETTEXTLENGTH, 0, 0)?;
        if count > 16_384 {
            return Err(Issue::Unsupported);
        }
        let mut content = vec![0u16; count + 1];
        let len = message(
            handle,
            WM_GETTEXT,
            content.len(),
            content.as_mut_ptr() as isize,
        )?;
        if len != count {
            return Err(Issue::Changed);
        }
        content.truncate(len);
        let text = String::from_utf16(&content).map_err(|_| Issue::Unavailable)?;
        if crate::privacy::redact(&text).1 != 0 {
            return Err(Issue::Private);
        }
        let rich = class != "edit";
        let content = units(&text, rich);
        let range = message(handle, EM_GETSEL, 0, 0)?;
        let start = range & 0xffff;
        let end = (range >> 16) & 0xffff;
        if start > end || end > content.len() {
            return Err(Issue::Unsupported);
        }
        Ok(Self {
            hwnd: handle.0 as usize,
            content,
            start,
            end,
            rich,
        })
    }

    pub(super) fn select(
        &self,
        root: HWND,
        field: &IUIAutomationElement,
        selection: Selection,
        commit: Commit<'_>,
    ) -> Result<Outcome> {
        let text = String::from_utf16(&self.content).map_err(|_| Issue::Unsupported)?;
        let range = selection.resolve(&text, self.end, true)?;
        if !valid_caret(&self.content, range.start) || !valid_caret(&self.content, range.end) {
            return Err(Issue::Unsupported);
        }
        if Self::read(root, field)? != *self
            || !unsafe { field.CurrentHasKeyboardFocus()? }.as_bool()
        {
            return Err(Issue::Changed);
        }
        commit.authorize()?;
        let _ = message(
            HWND(self.hwnd as *mut _),
            EM_SETSEL,
            range.start,
            range.end as isize,
        );
        super::verify(|| {
            Self::read(root, field).is_ok_and(|now| {
                now.content == self.content && now.start == range.start && now.end == range.end
            })
        })?;
        Ok(Outcome::Selected)
    }

    pub(super) fn insert(
        &self,
        root: HWND,
        field: &IUIAutomationElement,
        text: &str,
        commit: Commit<'_>,
    ) -> Result<Outcome> {
        if !self.can_insert() {
            return Err(Issue::Unsupported);
        }
        let mut units = units(&text.replace('\n', "\r\n"), self.rich);
        let mut expected = self.content.clone();
        expected.splice(self.start..self.end, units.iter().copied());
        if expected.len() > 16_384 || expected == self.content {
            return Err(Issue::Unsupported);
        }
        units.push(0);
        if Self::read(root, field)? != *self
            || !unsafe { field.CurrentHasKeyboardFocus()? }.as_bool()
        {
            return Err(Issue::Changed);
        }
        commit.authorize()?;
        let _ = message(
            HWND(self.hwnd as *mut _),
            EM_REPLACESEL,
            1,
            units.as_ptr() as isize,
        );
        super::verify(|| Self::read(root, field).is_ok_and(|now| now.content == expected))?;
        Ok(Outcome::Inserted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_offsets_use_the_editors_newline_width_and_complete_utf16() {
        let rich = units("👋\r\nx", true);
        let classic = units("👋\r\nx", false);
        assert_eq!(rich.len(), 4);
        assert_eq!(classic.len(), 5);
        assert_eq!(rich, units("👋\nx", true));
        assert!(!valid_caret(&rich, 1));
        assert!(valid_caret(&rich, 3));
        assert!(!valid_caret(&classic, 3));
        assert!(valid_caret(&classic, 4));
        assert!(!valid_caret(&classic, 10));
        let selection = Editor {
            hwnd: 0,
            content: rich,
            start: 0,
            end: 2,
            rich: true,
        };
        assert!(!selection.can_insert());
    }
}
