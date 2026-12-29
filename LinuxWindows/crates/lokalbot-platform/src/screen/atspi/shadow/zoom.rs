use super::super::{
    ACCESSIBLE, CALL_TIMEOUT, Connection, Node, TEXT, call, has_state, role, state,
};
use super::{ENABLED, verify, x11};
use crate::shadow::{Commit, Control, Issue, Outcome, Result};
use std::collections::HashMap;
use x11rb::rust_connection::RustConnection;
use zbus::zvariant::Value;

pub(super) struct Endpoint {
    bus: Connection,
    destination: String,
    path: String,
}

pub(super) fn level(bus: &Connection, node: &Node) -> Result<f64> {
    let states = node.states(bus)?;
    if !has_state(&states, state::SHOWING)
        || !has_state(&states, ENABLED)
        || has_state(&states, state::FOCUSED)
        || node.call::<_, u32>(bus, ACCESSIBLE, "GetRole", &())? != role::TEXT
    {
        return Err(Issue::Unavailable);
    }
    let label: String = node.call(bus, TEXT, "GetText", &(0i32, -1i32))?;
    label
        .trim()
        .strip_suffix('%')
        .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or(Issue::Unsupported)
}

impl Endpoint {
    pub(super) fn bind(x: &RustConnection, window: u32, pid: u32) -> Result<Self> {
        let destination =
            x11::property(x, window, b"_GTK_UNIQUE_BUS_NAME").ok_or(Issue::Unavailable)?;
        let path =
            x11::property(x, window, b"_GTK_WINDOW_OBJECT_PATH").ok_or(Issue::Unavailable)?;
        if !destination.starts_with(':')
            || !path
                .strip_prefix("/org/gnome/Evince/window/")
                .is_some_and(|s| s.parse::<u32>().is_ok())
        {
            return Err(Issue::Unsupported);
        }
        let bus = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.method_timeout(CALL_TIMEOUT).build())
            .map_err(|_| Issue::Unavailable)?;
        let owner: u32 = call(
            &bus,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            &destination,
        )?;
        if owner != pid {
            return Err(Issue::Changed);
        }
        Ok(Self {
            bus,
            destination,
            path,
        })
    }

    pub(super) fn perform(
        &self,
        control: Control,
        bus: &Connection,
        node: &Node,
        before: f64,
        commit: Commit<'_>,
    ) -> Result<Outcome> {
        let action = match control {
            Control::ZoomIn => "zoom-in",
            Control::ZoomOut => "zoom-out",
            _ => return Err(Issue::Unsupported),
        };
        let (x, xid) = x11::verified_window(commit.front)?;
        if x11::property(&x, xid, b"_GTK_WINDOW_OBJECT_PATH").as_ref() != Some(&self.path)
            || x11::property(&x, xid, b"_GTK_UNIQUE_BUS_NAME").as_ref() != Some(&self.destination)
            || level(bus, node)? != before
        {
            return Err(Issue::Changed);
        }
        let args = (
            action,
            Vec::<Value<'_>>::new(),
            HashMap::<&str, Value<'_>>::new(),
        );
        commit.authorize()?;
        let _ = self.bus.call_method(
            Some(self.destination.as_str()),
            self.path.as_str(),
            Some("org.gtk.Actions"),
            "Activate",
            &args,
        );
        verify(|| {
            level(bus, node).is_ok_and(|after| {
                if control == Control::ZoomIn {
                    after > before
                } else {
                    after < before
                }
            })
        })?;
        Ok(Outcome::Zoomed(control))
    }
}
