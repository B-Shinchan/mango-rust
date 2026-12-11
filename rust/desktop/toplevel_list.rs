use smithay::{
    delegate_foreign_toplevel_list,
    wayland::{
        foreign_toplevel_list::{
            ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
        },
        shell::xdg::ToplevelSurface,
    },
};

use super::{ClientWindow, Desktop, window_identifiers};

// Leave room for the Wayland message header, length, padding, and string terminator.
const MAX_LABEL_BYTES: usize = 4096 - 13;

pub(super) fn protocol_label(value: Option<&str>) -> &str {
    let value = value.unwrap_or_default();
    let mut end = value.len().min(MAX_LABEL_BYTES);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let bounded = &value[..end];
    bounded
        .split_once('\0')
        .map_or(bounded, |(prefix, _)| prefix)
}

impl ClientWindow {
    pub(crate) fn foreign_toplevel_id(&self) -> Option<String> {
        self.foreign_toplevel
            .as_ref()
            .map(ForeignToplevelHandle::identifier)
    }

    pub(super) fn close_foreign_toplevel(&mut self, list: &mut ForeignToplevelListState) {
        if let Some(handle) = self.foreign_toplevel.take() {
            list.remove_toplevel(&handle);
        }
    }

    pub(super) fn update_foreign_toplevel(&self) {
        let Some(handle) = &self.foreign_toplevel else {
            return;
        };
        let (app_id, title) = window_identifiers(&self.window);
        let app_id = protocol_label(app_id.as_deref());
        let title = protocol_label(title.as_deref());
        if handle.title() != title || handle.app_id() != app_id {
            handle.send_title(title);
            handle.send_app_id(app_id);
            handle.send_done();
        }
    }
}

impl Desktop {
    pub(super) fn publish_foreign_toplevel(
        &mut self,
        app_id: Option<&str>,
        title: Option<&str>,
    ) -> ForeignToplevelHandle {
        self.foreign_toplevels
            .new_toplevel::<Self>(protocol_label(title), protocol_label(app_id))
    }

    pub(crate) fn update_xdg_toplevel_metadata(&self, toplevel: &ToplevelSurface) {
        if let Some(entry) = self
            .windows
            .iter()
            .find(|entry| entry.window.toplevel() == Some(toplevel))
        {
            entry.update_foreign_toplevel();
        }
    }
}

impl ForeignToplevelListHandler for Desktop {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.foreign_toplevels
    }
}

delegate_foreign_toplevel_list!(Desktop);

#[cfg(test)]
mod tests {
    use super::{MAX_LABEL_BYTES, protocol_label};

    #[test]
    fn labels_fit_wayland_messages_and_keep_valid_utf8() {
        let title = format!("{}é", "a".repeat(MAX_LABEL_BYTES - 1));
        assert_eq!(protocol_label(Some(&title)).len(), MAX_LABEL_BYTES - 1);
        assert_eq!(protocol_label(Some("hello\0ignored")), "hello");
        assert_eq!(protocol_label(None), "");
    }
}
