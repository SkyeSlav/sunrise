//! A client mod's UDP datagram socket, opened for the mod whose call this is
//! (`crash::current_native_mod`) after that mod's own manifest declaration and
//! the player's permission, and closed when the client leaves or the
//! connection ends (`connection_left` / `connection_ended`). Dropping the
//! handle closes it too.
use crate::game::ClientGame;
use mod_api::{UdpRefusal, UdpSocketRef};

impl ClientGame<'_> {
    /// Opens a UDP socket on an ephemeral local port for
    /// [`mod_api::prelude::NetworkClientHost::open_udp_socket`].
    ///
    /// Checks, in order: this is a client; the caller is an identified native
    /// mod; that mod's own package declares `[native] udp_socket = true`; the
    /// player allowed that mod. Another mod's declaration never counts. An
    /// undecided permission queues a first-use notice for the Mods screen.
    pub(in crate::game) fn open_udp_socket(&self) -> Result<UdpSocketRef, UdpRefusal> {
        if !self.common.native_window() {
            return Err(UdpRefusal::OnServer);
        }
        let Some(owner) = mod_api::content::crash::current_native_mod() else {
            return Err(UdpRefusal::Unidentified);
        };
        let declared = self.common.mods.native.packages().iter().any(|package| {
            package.manifest.id == owner
                && package
                    .manifest
                    .native
                    .as_ref()
                    .is_some_and(|native| native.udp_socket)
        });
        if !declared {
            return Err(UdpRefusal::NotDeclared);
        }
        match self.client.settings.mods.udp_socket_permission(owner) {
            Some(true) => self.client.native_udp_sockets.open(Some(owner)),
            Some(false) => Err(UdpRefusal::NotAllowed),
            None => {
                self.client
                    .udp_socket_permission_notices
                    .lock()
                    .unwrap()
                    .insert(owner.to_owned());
                Err(UdpRefusal::NotAllowed)
            }
        }
    }

    /// Takes the mod ids whose first UDP open was refused because permission is still undecided.
    pub(in crate::game) fn take_udp_socket_permission_notices(
        &self,
    ) -> std::collections::BTreeSet<String> {
        std::mem::take(&mut *self.client.udp_socket_permission_notices.lock().unwrap())
    }

    /// Shows one system toast per mod whose first UDP open is still waiting on the player.
    pub(in crate::game) fn admit_udp_socket_permission_notices(
        &mut self,
        lp: &mut crate::game::ClientTurn,
    ) {
        for id in self.take_udp_socket_permission_notices() {
            let name = self
                .client
                .settings
                .mods
                .info
                .get(&id)
                .map(|info| info.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| id.clone());
            let undecided =
                sunrise_client::lang::get("sunrise.mods.udp_permission.state.undecided");
            let toast = sunrise_client::toasts::SystemToast::new(
                sunrise_client::text::Text::tr("sunrise.mods.udp_permission.title", &[&undecided]),
                Some(sunrise_client::text::Text::tr(
                    "sunrise.mods.udp_permission.notice",
                    &[&name],
                )),
            );
            self.add_system_toast(lp, None, toast);
        }
    }
}
