//! The test client's `wp_linux_drm_syncobj_v1`: the points that it gives with its buffers.

use std::fs::File;
use std::os::fd::AsFd;

use wayland_client::delegate_noop;
use wayland_protocols::wp::linux_drm_syncobj::v1::client::{
    wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
    wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
    wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
};

use super::{Client, ClientState};

const INTERFACE: &str = "wp_linux_drm_syncobj_manager_v1";

impl Client {
    pub fn is_offered_explicit_sync(&self) -> bool {
        let mut globals = self.state.announced_globals.iter();
        globals.any(|(_, interface)| interface == INTERFACE)
    }

    pub fn bind_explicit_sync(&mut self) -> WpLinuxDrmSyncobjManagerV1 {
        let mut globals = self.state.announced_globals.iter();
        let &(name, _) = globals
            .find(|(_, interface)| interface == INTERFACE)
            .expect("wp_linux_drm_syncobj_manager_v1");
        self.registry.bind(name, 1, &self.queue.handle(), ())
    }

    /// The object that gives the points of the window's buffers.
    pub fn points_of(
        &mut self,
        manager: &WpLinuxDrmSyncobjManagerV1,
        window: usize,
    ) -> WpLinuxDrmSyncobjSurfaceV1 {
        let surface = &self.state.windows[window].surface;
        manager.get_surface(surface, &self.queue.handle(), ())
    }

    /// The timeline that `file` names.
    pub fn import_timeline(
        &mut self,
        manager: &WpLinuxDrmSyncobjManagerV1,
        file: &File,
    ) -> WpLinuxDrmSyncobjTimelineV1 {
        manager.import_timeline(file.as_fd(), &self.queue.handle(), ())
    }
}

delegate_noop!(ClientState: WpLinuxDrmSyncobjManagerV1);
delegate_noop!(ClientState: WpLinuxDrmSyncobjSurfaceV1);
delegate_noop!(ClientState: WpLinuxDrmSyncobjTimelineV1);
