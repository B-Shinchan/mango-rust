use std::time::Duration;

use smithay::{
    delegate_xdg_activation,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    wayland::{
        compositor::get_parent,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};

use super::Desktop;

const TOKEN_LIFETIME: Duration = Duration::from_secs(10);
const MAX_PENDING_CLIENT_TOKENS: usize = 1024;

struct AuthorizedActivation(bool);

impl Desktop {
    fn prune_activation_tokens(&mut self) {
        self.xdg_activation
            .retain_tokens(|_, data| data.timestamp.elapsed() < TOKEN_LIFETIME);
    }

    pub(crate) fn spawn_environment(&mut self) -> Vec<(String, String)> {
        self.prune_activation_tokens();
        let (token, _) = self.xdg_activation.create_external_token(None);
        let mut env = self.config.env.clone();
        if let Some(backend) = self.session_backend {
            let kind = match backend {
                crate::backend::BackendKind::Native => "native",
                crate::backend::BackendKind::Nested => "nested",
            };
            env.push(("MANGO_BACKEND_KIND".into(), kind.into()));
        }
        env.push(("XDG_ACTIVATION_TOKEN".to_owned(), token.as_str().to_owned()));
        env
    }

    fn authorize_activation(&self, data: &XdgActivationTokenData) -> bool {
        let (Some(client), Some(source), Some((serial, seat))) =
            (&data.client_id, &data.surface, &data.serial)
        else {
            return false;
        };
        let owns_surface =
            |surface: &WlSurface| surface.client().is_some_and(|owner| owner.id() == *client);
        if !self.seat.owns(seat) || !owns_surface(source) {
            return false;
        }
        let keyboard = self.seat.get_keyboard().is_some_and(|keyboard| {
            keyboard.last_enter().is_some_and(|enter| *serial >= enter)
                && keyboard
                    .current_focus()
                    .and_then(|focus| focus.surface())
                    .is_some_and(|focus| owns_surface(&focus))
        });
        let pointer = self.seat.get_pointer().is_some_and(|pointer| {
            pointer.has_grab(*serial)
                && pointer
                    .current_focus()
                    .is_some_and(|focus| owns_surface(&focus))
        });
        keyboard || pointer
    }
}

impl XdgActivationHandler for Desktop {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.xdg_activation
    }

    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        self.prune_activation_tokens();
        if self.xdg_activation.tokens().count() >= MAX_PENDING_CLIENT_TOKENS {
            return false;
        }
        data.user_data
            .insert_if_missing(|| AuthorizedActivation(self.authorize_activation(&data)));
        true
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        mut surface: WlSurface,
    ) {
        if !self.xdg_activation.remove_token(&token) || data.timestamp.elapsed() >= TOKEN_LIFETIME {
            return;
        }
        while let Some(parent) = get_parent(&surface) {
            surface = parent;
        }
        let Some(index) = self.windows.iter().position(|entry| {
            entry.mapped
                && entry
                    .window
                    .toplevel()
                    .is_some_and(|toplevel| toplevel.wl_surface() == &surface)
        }) else {
            return;
        };
        let authorized = data.client_id.is_none()
            || data
                .user_data
                .get::<AuthorizedActivation>()
                .is_some_and(|allowed| allowed.0);
        if authorized || self.windows[index].activation_bypass {
            let id = self.windows[index].id;
            self.unminimize(index);
            self.focus_by_id(id);
        } else if self.focused() != Some(&self.windows[index].window) {
            self.windows[index].urgent = true;
        }
    }
}

delegate_xdg_activation!(Desktop);

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::wayland_server::Display;

    #[test]
    fn session_marker_follows_backend_even_with_conflicting_config() {
        use crate::backend::BackendKind;
        let display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        desktop
            .config
            .env
            .push(("MANGO_BACKEND_KIND".into(), "wrong".into()));
        for (backend, expected) in [
            (BackendKind::Native, "native"),
            (BackendKind::Nested, "nested"),
        ] {
            desktop.set_session_env(backend, "wayland-test".into(), "/tmp/test".into(), None);
            let env = desktop.spawn_environment();
            assert_eq!(
                env.iter()
                    .rev()
                    .find(|(key, _)| key == "MANGO_BACKEND_KIND")
                    .unwrap()
                    .1,
                expected
            );
        }
    }

    #[test]
    fn spawned_clients_receive_distinct_trusted_tokens_and_expired_tokens_are_pruned() {
        let display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        let mut expired = XdgActivationTokenData::default();
        expired.timestamp -= TOKEN_LIFETIME;
        desktop.xdg_activation.create_external_token(expired);

        let mut issued = Vec::new();
        for _ in 0..2 {
            let env = desktop.spawn_environment();
            let (_, token) = env
                .iter()
                .rev()
                .find(|(name, _)| name == "XDG_ACTIVATION_TOKEN")
                .unwrap();
            assert!(
                desktop
                    .xdg_activation
                    .tokens()
                    .any(|(key, data)| key.as_str() == token && data.client_id.is_none())
            );
            issued.push(token.clone());
        }
        assert_ne!(issued[0], issued[1]);
        assert_eq!(desktop.xdg_activation.tokens().count(), 2);
    }
}
