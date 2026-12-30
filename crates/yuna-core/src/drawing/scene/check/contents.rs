//! What the lists name, and the copies made of it: each entry names what its surface holds, at its
//! size, Yuna's copy of its shared memory by a name no other surface has, a dmabuf by a name no
//! other buffer has; its content's generation grows with each change; and the changes the scene is
//! told of keep a copy of each surface's shared memory equal to it.

use std::collections::HashMap;

use smithay::backend::renderer::buffer_dimensions;
use smithay::backend::renderer::utils::{CommitCounter, with_renderer_surface_state};
use smithay::wayland::dmabuf::get_dmabuf;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_render::ClientBuffers;
use yuna_scene::{BufferSize, Content, Entry};
use yuna_types::{BufferId, BufferRect};

use crate::drawing::scene::copies::Copies;
use crate::drawing::scene::picture::{Picture, whole_of};
use crate::output::to_i32;

/// The buffers and generations the lists named, and the clients' objects they stand for.
#[derive(Debug, Default)]
pub(super) struct Contents {
    /// The name of each dmabuf.
    names: HashMap<ObjectId, BufferId>,
    /// What each name was given to: a dmabuf, or the surface whose shared memory Yuna copies.
    named: HashMap<BufferId, ObjectId>,
    /// What each surface held when a list last drew it: its buffer, Smithay's count of its
    /// changes, and the generation the list gave.
    surfaces: HashMap<ObjectId, (ObjectId, CommitCounter, u64)>,
    /// A copy of each surface's shared memory, changed as the renderer's texture of it is.
    copied: HashMap<BufferId, Copied>,
}

/// A copy of a surface's shared memory.
#[derive(Debug)]
struct Copied {
    /// The generation of its content.
    generation: u64,
    pixels: Vec<u8>,
}

impl Contents {
    /// Checks that `entry` draws the buffer `surface` holds, by a name that is its own, or the
    /// surface's for shared memory, at a generation that grew if its content changed since a list
    /// last drew it.
    pub(super) fn check_name(&mut self, entry: &Entry, surface: &WlSurface) {
        let Content::Buffer {
            buffer: name,
            size,
            generation,
            ..
        } = entry.content
        else {
            panic!("an entry of a surface draws no buffer: {entry:?}");
        };
        let held = with_renderer_surface_state(surface, |data| {
            let buffer = data.buffer()?;
            let size = buffer_dimensions(buffer)?;
            Some((buffer.clone(), size, data.current_commit()))
        });
        let Some((held, held_size, commit)) = held.flatten() else {
            panic!("{surface:?} holds no buffer, and the scene draws one: {entry:?}");
        };
        let buffer = held.id();
        assert_eq!(
            (to_i32(size.width), to_i32(size.height)),
            (held_size.w, held_size.h),
            "the size of {buffer:?}, which {surface:?} holds"
        );
        let is_dmabuf = get_dmabuf(&held).is_ok();
        let object = if is_dmabuf {
            buffer.clone()
        } else {
            surface.id()
        };
        let first = self.named.entry(name).or_insert_with(|| object.clone());
        assert_eq!(
            *first, object,
            "{name:?} names the first, and is drawn for {surface:?}, which holds {buffer:?}"
        );
        // One destroyed and still shown has lost its name: another surface gives it a new one.
        if is_dmabuf && held.is_alive() {
            let known = *self.names.entry(buffer.clone()).or_insert(name);
            assert_eq!(known, name, "{buffer:?} changed its name");
        }
        let now = (buffer, commit, generation);
        if let Some(last) = self.surfaces.insert(surface.id(), now.clone()) {
            let changed = (&last.0, last.1) != (&now.0, now.1);
            assert!(
                now.2 > last.2 || (now.2 == last.2 && !changed),
                "{surface:?}'s content went from {last:?} to {now:?}"
            );
        }
    }

    /// Checks that what `picture` says changed in each surface's shared memory, read from `copies`,
    /// is all that changed: a copy to which only that is copied is the client's buffer still.
    pub(super) fn check_copies(&mut self, picture: &Picture, copies: &mut Copies) {
        self.copied.retain(|&name, _| copies.has(name));
        for surface in &picture.surfaces {
            let (name, size) = (surface.buffer.id, surface.buffer.size);
            let generation = surface.generation;
            let is_last = |copied: &Copied| copied.generation == generation;
            if self.copied.get(&name).is_some_and(is_last) {
                continue;
            }
            let last = self.copied.remove(&name);
            // One that is no shared memory, or that its client shrank.
            let Some(pixels) = read_whole(copies, name, size) else {
                continue;
            };
            // With no last content, or a change since an older one, it is copied whole.
            if let Some(mut last) = last
                && let Some(changed) = picture.damage_since(surface, last.generation)
            {
                for &rect in changed {
                    copy_rect(&pixels, &mut last.pixels, rect, size);
                }
                if let Some((x, y)) = first_difference(&last.pixels, &pixels, size) {
                    panic!(
                        "surface {:?}: pixel ({x}, {y}) of its buffer of {size:?} changed outside \
                         {changed:?}, which the scene is told of",
                        surface.id
                    );
                }
            }
            self.copied.insert(name, Copied { generation, pixels });
        }
    }
}

/// The bytes of a pixel of shared memory, in both formats Yuna announces.
const PIXEL: usize = 4;

/// The pixels of the buffer `name`, of `size`; none if it is not in shared memory, or its pool no
/// longer holds it.
fn read_whole(copies: &mut Copies, name: BufferId, size: BufferSize) -> Option<Vec<u8>> {
    let mut pixels = vec![0; size.width as usize * size.height as usize * PIXEL];
    copies
        .copy(name, whole_of(size), &mut pixels)
        .then_some(pixels)
}

/// Copies `rect` of `from` to `into`, two buffers of `size`.
fn copy_rect(from: &[u8], into: &mut [u8], rect: BufferRect, size: BufferSize) {
    let stride = size.width as usize * PIXEL;
    let (start, end) = (rect.x as usize, (rect.x + rect.width) as usize);
    for row in rect.y as usize..(rect.y + rect.height) as usize {
        let bytes = row * stride + start * PIXEL..row * stride + end * PIXEL;
        into[bytes.clone()].copy_from_slice(&from[bytes]);
    }
}

/// The first pixel that differs between two buffers of `size`.
fn first_difference(one: &[u8], other: &[u8], size: BufferSize) -> Option<(usize, usize)> {
    if one == other {
        return None;
    }
    let (one, other) = (one.as_chunks::<PIXEL>().0, other.as_chunks::<PIXEL>().0);
    let at = one
        .iter()
        .zip(other)
        .position(|(one, other)| one != other)?;
    let width = size.width as usize;
    Some((at % width, at / width))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixel_changed_outside_what_was_copied_is_found() {
        let size = BufferSize {
            width: 8,
            height: 4,
        };
        let old = vec![0; 8 * 4 * PIXEL];
        let mut new = old.clone();
        new[(2 * 8 + 5) * PIXEL] = 1;
        let copied = |x, y, width, height| {
            let mut copy = old.clone();
            let rect = BufferRect {
                x,
                y,
                width,
                height,
            };
            copy_rect(&new, &mut copy, rect, size);
            first_difference(&copy, &new, size)
        };
        assert_eq!(copied(5, 2, 1, 1), None);
        assert_eq!(copied(0, 0, 8, 4), None);
        assert_eq!(copied(6, 0, 2, 4), Some((5, 2)));
        assert_eq!(copied(0, 0, 5, 4), Some((5, 2)));
        assert_eq!(copied(5, 1, 1, 1), Some((5, 2)));
    }
}
