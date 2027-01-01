//! What a kernel answers to the calls that drive a screen, asked step by step: of the played one by `calls.rs`, of a real
//! one by the example `describe`, in the test machine. So what is played is what was seen.

use std::error::Error;
use std::time::Duration;

use rustix::io::Errno;
use yuna_kms::{BlobId, Commit, ConnectorId, CrtcId, Event, Kernel, Object, PropertyId, Request};

type Done<T = ()> = Result<T, Box<dyn Error>>;

/// Given back by the kernel, all its bits with it.
const TOKEN: u64 = 0xfedc_ba98_7654_3210;

/// A kernel, one of its CRTCs and the connector that it drives.
pub struct Steps<'a> {
    pub kernel: &'a dyn Kernel,
    /// Lets time go by: until the kernel has events, or for so long at most.
    pub wait: &'a dyn Fn(Duration),
    pub connector: ConnectorId,
    pub crtc: CrtcId,
}

impl Steps<'_> {
    /// The number of `object`'s property `name`, and its value now.
    fn named(&self, object: Object, name: &str) -> Done<(PropertyId, u64)> {
        for (id, value) in self.kernel.properties(object)? {
            if self.kernel.property(id)?.name == name {
                return Ok((id, value));
            }
        }
        Err(format!("{object:?} has no {name}").into())
    }

    fn is_on(&self) -> Done<bool> {
        Ok(self.named(Object::Crtc(self.crtc), "ACTIVE")?.1 == 1)
    }

    /// As [`Kernel::commit`], but tried again for a second while the display is busy: nothing tells when a commit
    /// without a token is done.
    fn commit(&self, request: &Request, token: Option<u64>) -> rustix::io::Result<()> {
        let may_go_dark = true;
        for _ in 0..1000 {
            let show = Commit::Show { token, may_go_dark };
            match self.kernel.commit(request, show) {
                Err(Errno::BUSY) => (self.wait)(Duration::from_millis(1)),
                done => return done,
            }
        }
        Err(Errno::BUSY)
    }

    /// Commits `request`, which changes the CRTC alone, and waits for the kernel to say that it shows.
    fn show(&self, request: &Request) -> Done {
        if !self.kernel.events()?.is_empty() {
            return Err("a flip that nobody asked for".into());
        }
        self.commit(request, Some(TOKEN))?;
        (self.wait)(Duration::from_secs(5));
        let events = self.kernel.events()?;
        match events[..] {
            [
                Event::Flipped {
                    crtc: shown,
                    token: TOKEN,
                    ..
                },
            ] if shown == self.crtc => Ok(()),
            _ => Err(format!("no flip of this commit: {events:?}").into()),
        }
    }

    /// Takes everything off the CRTC, which is on.
    pub fn turn_off(&self) -> Done {
        let crtc = Object::Crtc(self.crtc);
        if !self.is_on()? {
            return Err("there is nothing to turn off".into());
        }
        let mut request = Request::new();
        request.set(crtc, self.named(crtc, "ACTIVE")?.0, 0);
        request.set(crtc, self.named(crtc, "MODE_ID")?.0, 0);
        let connector = Object::Connector(self.connector);
        request.set(connector, self.named(connector, "CRTC_ID")?.0, 0);
        let mut alone = Request::new();
        for plane in self.kernel.planes()?.into_iter().map(Object::Plane) {
            let (shown_on, on) = self.named(plane, "CRTC_ID")?;
            let (picture, _) = self.named(plane, "FB_ID")?;
            if on == 0 || on == u64::from(self.crtc.0) {
                for request in [&mut request, &mut alone] {
                    request.set(plane, shown_on, 0);
                    request.set(plane, picture, 0);
                }
            }
        }
        self.show(&request)?;
        if self.is_on()? {
            return Err("the CRTC is still on".into());
        }
        // It is off and stays so, and its planes are attached to nothing now: no flip will come, and the kernel takes
        // no token for one, which a test does not foresee.
        for request in [&request, &alone] {
            let may_go_dark = true;
            self.kernel.commit(request, Commit::Test { may_go_dark })?;
            if self.commit(request, Some(TOKEN)) != Err(Errno::INVAL) {
                return Err("a token was taken for a flip that cannot come".into());
            }
            self.commit(request, None)?;
        }
        if !self.kernel.events()?.is_empty() {
            return Err("a commit without a token told a flip".into());
        }
        Ok(())
    }

    /// Drives the CRTC, which is off, and its monitor at the first mode, without a picture.
    pub fn show_black(&self) -> Done {
        let modes = self.kernel.connector(self.connector, false)?.modes;
        let mode = modes.first().ok_or("the monitor has no mode")?;
        let blob = self.kernel.create_blob(&mode.to_bytes())?;
        if self.kernel.blob(blob)? != mode.to_bytes() {
            return Err("the kernel gives other bytes back".into());
        }
        let (monitor, crtc) = (Object::Connector(self.connector), Object::Crtc(self.crtc));
        let on_it = (self.named(monitor, "CRTC_ID")?.0, self.crtc.0.into());
        let active = self.named(crtc, "ACTIVE")?.0;
        let (mode_id, _) = self.named(crtc, "MODE_ID")?;
        let mut request = Request::new();
        request.set(crtc, active, 1);
        // On without a mode, then with one that nothing is driven by: neither is a state.
        for more in [None, Some((mode_id, u64::from(blob.0)))] {
            if let Some((property, value)) = more {
                request.set(crtc, property, value);
            }
            let may_go_dark = true;
            let test = self.kernel.commit(&request, Commit::Test { may_go_dark });
            if test != Err(Errno::INVAL) {
                return Err(format!("half a screen was lit: {test:?}").into());
            }
        }
        request.set(monitor, on_it.0, on_it.1);
        let test = |may_go_dark| self.kernel.commit(&request, Commit::Test { may_go_dark });
        if test(false) != Err(Errno::INVAL) {
            return Err("a screen was to be lit without going dark first".into());
        }
        test(true)?;
        self.show(&request)?;
        // As soon as it is committed: the kernel keeps what a property points to.
        self.kernel.destroy_blob(blob)?;
        let (_, now) = self.named(crtc, "MODE_ID")?;
        if self.kernel.blob(BlobId(now as u32))? != mode.to_bytes() {
            return Err("the CRTC has another mode".into());
        }
        if !self.is_on()? {
            return Err("the CRTC is still off".into());
        }
        // The same mode from other bytes of the same worth: nothing goes dark.
        let same = self.kernel.create_blob(&mode.to_bytes())?;
        let mut request = Request::new();
        request.set(crtc, mode_id, same.0.into());
        let may_go_dark = false;
        self.kernel.commit(&request, Commit::Test { may_go_dark })?;
        self.kernel.destroy_blob(same)?;
        self.plane_alone()
    }

    /// A plane has a CRTC and a picture, or neither; and one commit at a time waits for its flip.
    fn plane_alone(&self) -> Done {
        let mut planes = self.kernel.planes()?.into_iter().map(Object::Plane);
        let plane = planes.next().ok_or("the card has no plane")?;
        let mut request = Request::new();
        request.set(plane, self.named(plane, "CRTC_ID")?.0, self.crtc.0.into());
        let may_go_dark = false;
        let test = self.kernel.commit(&request, Commit::Test { may_go_dark });
        if test != Err(Errno::INVAL) {
            return Err(format!("a plane showed nothing: {test:?}").into());
        }
        let crtc = Object::Crtc(self.crtc);
        let mut nothing_new = Request::new();
        nothing_new.set(crtc, self.named(crtc, "ACTIVE")?.0, 1);
        let token = Some(TOKEN);
        let twice = [(); 2].map(|()| {
            self.kernel
                .commit(&nothing_new, Commit::Show { token, may_go_dark })
        });
        if twice != [Ok(()), Err(Errno::BUSY)] {
            return Err(format!("two commits at once: {twice:?}").into());
        }
        (self.wait)(Duration::from_secs(5));
        let flips = self.kernel.events()?.len();
        if flips != 1 {
            return Err(format!("{flips} flips of one commit").into());
        }
        Ok(())
    }
}
