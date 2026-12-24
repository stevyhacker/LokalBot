use gpui_kit::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, Styled as _, Subscription, Window,
    div,
};

pub struct HomeFocus {
    handle: FocusHandle,
    _lost: Subscription,
}

impl HomeFocus {
    pub fn new<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> Self {
        let handle = cx.focus_handle();
        window.focus(&handle, cx);
        let home = handle.clone();
        Self {
            handle,
            _lost: cx.on_focus_lost(window, move |_, window, cx| window.focus(&home, cx)),
        }
    }

    pub fn anchor(&self) -> impl IntoElement + use<> {
        div().absolute().size_0().track_focus(&self.handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Pressable as _;
    use gpui_kit::prelude::FluentBuilder as _;
    use gpui_kit::{
        AppContext as _, Entity, KeyUpEvent, Keystroke, ParentElement as _, PlatformInput, Render,
        StatefulInteractiveElement as _, TestAppContext, WindowHandle, WindowOptions, base::Root,
        px,
    };

    struct Page {
        home_focus: HomeFocus,
        shows_first: bool,
        pressed: Vec<&'static str>,
    }

    impl Page {
        fn row(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
            div()
                .id(id)
                .size(px(40.))
                .pressable()
                .on_click(cx.listener(move |this, _, _, _| this.pressed.push(id)))
        }
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(self.home_focus.anchor())
                .when(self.shows_first, |this| this.child(self.row("first", cx)))
                .child(self.row("second", cx))
        }
    }

    fn open(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<Page>) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            let (window, page) =
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| Page {
                        home_focus: HomeFocus::new(window, cx),
                        shows_first: true,
                        pressed: Vec::new(),
                    })
                })
                .unwrap();
            (window.downcast::<Root>().unwrap(), page)
        })
    }

    fn press(window: WindowHandle<Root>, keys: &str, cx: &mut TestAppContext) {
        for key in keys.split(' ') {
            cx.simulate_keystrokes(window.into(), key);
            let released = PlatformInput::KeyUp(KeyUpEvent {
                keystroke: Keystroke::parse(key).unwrap(),
            });
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(released, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn tab_works_before_anything_is_clicked(cx: &mut TestAppContext) {
        let (window, page) = open(cx);
        cx.run_until_parked();
        press(window, "tab enter tab enter", cx);
        assert_eq!(
            page.read_with(cx, |page, _| page.pressed.clone()),
            ["first", "second"]
        );
    }

    #[gpui_kit::test]
    fn tab_still_works_after_the_focused_element_disappears(cx: &mut TestAppContext) {
        let (window, page) = open(cx);
        cx.run_until_parked();
        press(window, "tab", cx);
        page.update(cx, |page, cx| {
            page.shows_first = false;
            cx.notify();
        });
        cx.run_until_parked();
        press(window, "tab enter", cx);
        assert_eq!(
            page.read_with(cx, |page, _| page.pressed.clone()),
            ["second"]
        );
    }
}
