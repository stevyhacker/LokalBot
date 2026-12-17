use x11rb::connection::Connection as _;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::FrontApp;
use crate::shadow::{Issue, Result};

const MOVE_TOLERANCE_SQ: i32 = 24 * 24;

pub(crate) struct Watch {
    x: RustConnection,
    root: u32,
    position: (i16, i16),
}

impl Watch {
    pub(crate) fn arm() -> Result<Self> {
        fn subscribe() -> anyhow::Result<Watch> {
            let (x, screen) = x11rb::connect(None)?;
            let root = x.setup().roots[screen].root;
            let version = x.xinput_xi_query_version(2, 1)?.reply()?;
            anyhow::ensure!((version.major_version, version.minor_version) >= (2, 1));
            let mask = EventMask {
                deviceid: Device::ALL_MASTER.into(),
                mask: vec![XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_BUTTON_PRESS],
            };
            x.xinput_xi_select_events(root, &[mask])?.check()?;
            let point = x.query_pointer(root)?.reply()?;
            anyhow::ensure!(point.same_screen);
            Ok(Watch {
                x,
                root,
                position: (point.root_x, point.root_y),
            })
        }
        subscribe().map_err(|_| Issue::Unavailable)
    }

    pub(crate) fn unchanged(&self) -> bool {
        self.x
            .query_pointer(self.root)
            .ok()
            .and_then(|query| query.reply().ok())
            .is_some_and(|point| {
                if !point.same_screen {
                    return false;
                }
                let dx = i32::from(point.root_x) - i32::from(self.position.0);
                let dy = i32::from(point.root_y) - i32::from(self.position.1);
                dx * dx + dy * dy <= MOVE_TOLERANCE_SQ
            })
            && matches!(self.x.poll_for_event(), Ok(None))
    }
}

pub(super) fn verified_window(app: &FrontApp) -> Result<(RustConnection, u32)> {
    fn connection(app: &FrontApp) -> Option<(RustConnection, u32)> {
        let (x, _) = x11rb::connect(None).ok()?;
        let window = u32::try_from(app.window?).ok()?;
        let spec = ClientIdSpec {
            client: window,
            mask: ClientIdMask::LOCAL_CLIENT_PID,
        };
        let ids = x.res_query_client_ids(&[spec]).ok()?.reply().ok()?.ids;
        let pid = ids
            .iter()
            .find(|id| id.spec.mask.contains(ClientIdMask::LOCAL_CLIENT_PID))?
            .value
            .first()?;
        (*pid == app.pid?).then_some((x, window))
    }
    connection(app).ok_or(Issue::Unavailable)
}

pub(super) fn has_input_focus(x: &RustConnection, window: u32) -> bool {
    x.get_input_focus()
        .ok()
        .and_then(|request| request.reply().ok())
        .is_some_and(|result| {
            if result.focus == window {
                return true;
            }
            let child = result.focus;
            if !x
                .query_tree(child)
                .ok()
                .and_then(|request| request.reply().ok())
                .is_some_and(|tree| tree.parent == window)
            {
                return false;
            }
            let specs = [child, window].map(|client| ClientIdSpec {
                client,
                mask: ClientIdMask::LOCAL_CLIENT_PID,
            });
            let owner = |spec| {
                x.res_query_client_ids(&[spec])
                    .ok()?
                    .reply()
                    .ok()?
                    .ids
                    .into_iter()
                    .find(|id| id.spec.mask.contains(ClientIdMask::LOCAL_CLIENT_PID))?
                    .value
                    .into_iter()
                    .next()
            };
            owner(specs[0]).is_some_and(|id| Some(id) == owner(specs[1]))
        })
}

pub(super) fn property(x: &RustConnection, window: u32, name: &[u8]) -> Option<String> {
    let atom = x.intern_atom(true, name).ok()?.reply().ok()?.atom;
    let reply = x
        .get_property(false, window, atom, AtomEnum::ANY, 0, 64)
        .ok()?
        .reply()
        .ok()?;
    if reply.format != 8 || reply.bytes_after != 0 {
        return None;
    }
    String::from_utf8(reply.value).ok()
}
