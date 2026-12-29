//! Every message of the protocols that Yuna has the code of, between its type and its arguments in a
//! row, and every enumeration: what the tests compare.
//!
//! Written by `crates/yuna-wayland-generator`: change the generator, never this file.

use yuna_wayland::protocol;
use yuna_wayland::wire::{Argument, NotSent, ObjectId, Received, Request, Sent, Server};

/// Reads a request as its type, and gives its arguments in the protocol's order. Whether it has a type.
pub fn read(request: Request<'_>, mut each: impl FnMut(Received<'_>)) -> bool {
    match request.interface.name {
        "wl_display" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_display::Request::Sync { callback } => {
                each(Argument::NewObject(callback));
            }
            protocol::wayland::wl_display::Request::GetRegistry { registry } => {
                each(Argument::NewObject(registry));
            }
        },
        "wl_compositor" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_compositor::Request::CreateSurface { id } => {
                each(Argument::NewObject(id));
            }
            protocol::wayland::wl_compositor::Request::CreateRegion { id } => {
                each(Argument::NewObject(id));
            }
            protocol::wayland::wl_compositor::Request::Release => {}
        },
        "wl_shm_pool" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_shm_pool::Request::CreateBuffer {
                id,
                offset,
                width,
                height,
                stride,
                format,
            } => {
                each(Argument::NewObject(id));
                each(Argument::Int(offset));
                each(Argument::Int(width));
                each(Argument::Int(height));
                each(Argument::Int(stride));
                each(Argument::Uint(format));
            }
            protocol::wayland::wl_shm_pool::Request::Destroy => {}
            protocol::wayland::wl_shm_pool::Request::Resize { size } => {
                each(Argument::Int(size));
            }
        },
        "wl_shm" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_shm::Request::CreatePool { id, fd, size } => {
                each(Argument::NewObject(id));
                each(Argument::Descriptor(fd));
                each(Argument::Int(size));
            }
            protocol::wayland::wl_shm::Request::Release => {}
        },
        "wl_buffer" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_buffer::Request::Destroy => {}
        },
        "wl_data_offer" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_data_offer::Request::Accept { serial, mime_type } => {
                each(Argument::Uint(serial));
                each(Argument::Text(mime_type));
            }
            protocol::wayland::wl_data_offer::Request::Receive { mime_type, fd } => {
                each(Argument::Text(Some(mime_type)));
                each(Argument::Descriptor(fd));
            }
            protocol::wayland::wl_data_offer::Request::Destroy => {}
            protocol::wayland::wl_data_offer::Request::Finish => {}
            protocol::wayland::wl_data_offer::Request::SetActions {
                dnd_actions,
                preferred_action,
            } => {
                each(Argument::Uint(dnd_actions));
                each(Argument::Uint(preferred_action));
            }
        },
        "wl_data_source" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_data_source::Request::Offer { mime_type } => {
                each(Argument::Text(Some(mime_type)));
            }
            protocol::wayland::wl_data_source::Request::Destroy => {}
            protocol::wayland::wl_data_source::Request::SetActions { dnd_actions } => {
                each(Argument::Uint(dnd_actions));
            }
        },
        "wl_data_device" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                serial,
            } => {
                each(Argument::Object(source));
                each(Argument::Object(Some(origin)));
                each(Argument::Object(icon));
                each(Argument::Uint(serial));
            }
            protocol::wayland::wl_data_device::Request::SetSelection { source, serial } => {
                each(Argument::Object(source));
                each(Argument::Uint(serial));
            }
            protocol::wayland::wl_data_device::Request::Release => {}
        },
        "wl_data_device_manager" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_data_device_manager::Request::CreateDataSource { id } => {
                each(Argument::NewObject(id));
            }
            protocol::wayland::wl_data_device_manager::Request::GetDataDevice { id, seat } => {
                each(Argument::NewObject(id));
                each(Argument::Object(Some(seat)));
            }
            protocol::wayland::wl_data_device_manager::Request::Release => {}
        },
        "wl_shell" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_shell::Request::GetShellSurface { id, surface } => {
                each(Argument::NewObject(id));
                each(Argument::Object(Some(surface)));
            }
        },
        "wl_shell_surface" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_shell_surface::Request::Pong { serial } => {
                each(Argument::Uint(serial));
            }
            protocol::wayland::wl_shell_surface::Request::Move { seat, serial } => {
                each(Argument::Object(Some(seat)));
                each(Argument::Uint(serial));
            }
            protocol::wayland::wl_shell_surface::Request::Resize {
                seat,
                serial,
                edges,
            } => {
                each(Argument::Object(Some(seat)));
                each(Argument::Uint(serial));
                each(Argument::Uint(edges));
            }
            protocol::wayland::wl_shell_surface::Request::SetToplevel => {}
            protocol::wayland::wl_shell_surface::Request::SetTransient {
                parent,
                x,
                y,
                flags,
            } => {
                each(Argument::Object(Some(parent)));
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Uint(flags));
            }
            protocol::wayland::wl_shell_surface::Request::SetFullscreen {
                method,
                framerate,
                output,
            } => {
                each(Argument::Uint(method));
                each(Argument::Uint(framerate));
                each(Argument::Object(output));
            }
            protocol::wayland::wl_shell_surface::Request::SetPopup {
                seat,
                serial,
                parent,
                x,
                y,
                flags,
            } => {
                each(Argument::Object(Some(seat)));
                each(Argument::Uint(serial));
                each(Argument::Object(Some(parent)));
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Uint(flags));
            }
            protocol::wayland::wl_shell_surface::Request::SetMaximized { output } => {
                each(Argument::Object(output));
            }
            protocol::wayland::wl_shell_surface::Request::SetTitle { title } => {
                each(Argument::Text(Some(title)));
            }
            protocol::wayland::wl_shell_surface::Request::SetClass { class_ } => {
                each(Argument::Text(Some(class_)));
            }
        },
        "wl_surface" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_surface::Request::Destroy => {}
            protocol::wayland::wl_surface::Request::Attach { buffer, x, y } => {
                each(Argument::Object(buffer));
                each(Argument::Int(x));
                each(Argument::Int(y));
            }
            protocol::wayland::wl_surface::Request::Damage {
                x,
                y,
                width,
                height,
            } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::wayland::wl_surface::Request::Frame { callback } => {
                each(Argument::NewObject(callback));
            }
            protocol::wayland::wl_surface::Request::SetOpaqueRegion { region } => {
                each(Argument::Object(region));
            }
            protocol::wayland::wl_surface::Request::SetInputRegion { region } => {
                each(Argument::Object(region));
            }
            protocol::wayland::wl_surface::Request::Commit => {}
            protocol::wayland::wl_surface::Request::SetBufferTransform { transform } => {
                each(Argument::Int(transform));
            }
            protocol::wayland::wl_surface::Request::SetBufferScale { scale } => {
                each(Argument::Int(scale));
            }
            protocol::wayland::wl_surface::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::wayland::wl_surface::Request::Offset { x, y } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
            }
            protocol::wayland::wl_surface::Request::GetRelease { callback } => {
                each(Argument::NewObject(callback));
            }
        },
        "wl_seat" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_seat::Request::GetPointer { id } => {
                each(Argument::NewObject(id));
            }
            protocol::wayland::wl_seat::Request::GetKeyboard { id } => {
                each(Argument::NewObject(id));
            }
            protocol::wayland::wl_seat::Request::GetTouch { id } => {
                each(Argument::NewObject(id));
            }
            protocol::wayland::wl_seat::Request::Release => {}
        },
        "wl_pointer" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_pointer::Request::SetCursor {
                serial,
                surface,
                hotspot_x,
                hotspot_y,
            } => {
                each(Argument::Uint(serial));
                each(Argument::Object(surface));
                each(Argument::Int(hotspot_x));
                each(Argument::Int(hotspot_y));
            }
            protocol::wayland::wl_pointer::Request::Release => {}
        },
        "wl_keyboard" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_keyboard::Request::Release => {}
        },
        "wl_touch" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_touch::Request::Release => {}
        },
        "wl_output" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_output::Request::Release => {}
        },
        "wl_region" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_region::Request::Destroy => {}
            protocol::wayland::wl_region::Request::Add {
                x,
                y,
                width,
                height,
            } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::wayland::wl_region::Request::Subtract {
                x,
                y,
                width,
                height,
            } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
        },
        "wl_subcompositor" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_subcompositor::Request::Destroy => {}
            protocol::wayland::wl_subcompositor::Request::GetSubsurface {
                id,
                surface,
                parent,
            } => {
                each(Argument::NewObject(id));
                each(Argument::Object(Some(surface)));
                each(Argument::Object(Some(parent)));
            }
        },
        "wl_subsurface" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_subsurface::Request::Destroy => {}
            protocol::wayland::wl_subsurface::Request::SetPosition { x, y } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
            }
            protocol::wayland::wl_subsurface::Request::PlaceAbove { sibling } => {
                each(Argument::Object(Some(sibling)));
            }
            protocol::wayland::wl_subsurface::Request::PlaceBelow { sibling } => {
                each(Argument::Object(Some(sibling)));
            }
            protocol::wayland::wl_subsurface::Request::SetSync => {}
            protocol::wayland::wl_subsurface::Request::SetDesync => {}
        },
        "wl_fixes" => match request.read().expect("a request of its type") {
            protocol::wayland::wl_fixes::Request::Destroy => {}
            protocol::wayland::wl_fixes::Request::DestroyRegistry { registry } => {
                each(Argument::Object(Some(registry)));
            }
            protocol::wayland::wl_fixes::Request::AckGlobalRemove { registry, name } => {
                each(Argument::Object(Some(registry)));
                each(Argument::Uint(name));
            }
        },
        "xdg_wm_base" => match request.read().expect("a request of its type") {
            protocol::xdg_shell::xdg_wm_base::Request::Destroy => {}
            protocol::xdg_shell::xdg_wm_base::Request::CreatePositioner { id } => {
                each(Argument::NewObject(id));
            }
            protocol::xdg_shell::xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                each(Argument::NewObject(id));
                each(Argument::Object(Some(surface)));
            }
            protocol::xdg_shell::xdg_wm_base::Request::Pong { serial } => {
                each(Argument::Uint(serial));
            }
        },
        "xdg_positioner" => match request.read().expect("a request of its type") {
            protocol::xdg_shell::xdg_positioner::Request::Destroy => {}
            protocol::xdg_shell::xdg_positioner::Request::SetSize { width, height } => {
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::xdg_shell::xdg_positioner::Request::SetAnchorRect {
                x,
                y,
                width,
                height,
            } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::xdg_shell::xdg_positioner::Request::SetAnchor { anchor } => {
                each(Argument::Uint(anchor));
            }
            protocol::xdg_shell::xdg_positioner::Request::SetGravity { gravity } => {
                each(Argument::Uint(gravity));
            }
            protocol::xdg_shell::xdg_positioner::Request::SetConstraintAdjustment {
                constraint_adjustment,
            } => {
                each(Argument::Uint(constraint_adjustment));
            }
            protocol::xdg_shell::xdg_positioner::Request::SetOffset { x, y } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
            }
            protocol::xdg_shell::xdg_positioner::Request::SetReactive => {}
            protocol::xdg_shell::xdg_positioner::Request::SetParentSize {
                parent_width,
                parent_height,
            } => {
                each(Argument::Int(parent_width));
                each(Argument::Int(parent_height));
            }
            protocol::xdg_shell::xdg_positioner::Request::SetParentConfigure { serial } => {
                each(Argument::Uint(serial));
            }
        },
        "xdg_surface" => match request.read().expect("a request of its type") {
            protocol::xdg_shell::xdg_surface::Request::Destroy => {}
            protocol::xdg_shell::xdg_surface::Request::GetToplevel { id } => {
                each(Argument::NewObject(id));
            }
            protocol::xdg_shell::xdg_surface::Request::GetPopup {
                id,
                parent,
                positioner,
            } => {
                each(Argument::NewObject(id));
                each(Argument::Object(parent));
                each(Argument::Object(Some(positioner)));
            }
            protocol::xdg_shell::xdg_surface::Request::SetWindowGeometry {
                x,
                y,
                width,
                height,
            } => {
                each(Argument::Int(x));
                each(Argument::Int(y));
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::xdg_shell::xdg_surface::Request::AckConfigure { serial } => {
                each(Argument::Uint(serial));
            }
        },
        "xdg_toplevel" => match request.read().expect("a request of its type") {
            protocol::xdg_shell::xdg_toplevel::Request::Destroy => {}
            protocol::xdg_shell::xdg_toplevel::Request::SetParent { parent } => {
                each(Argument::Object(parent));
            }
            protocol::xdg_shell::xdg_toplevel::Request::SetTitle { title } => {
                each(Argument::Text(Some(title)));
            }
            protocol::xdg_shell::xdg_toplevel::Request::SetAppId { app_id } => {
                each(Argument::Text(Some(app_id)));
            }
            protocol::xdg_shell::xdg_toplevel::Request::ShowWindowMenu { seat, serial, x, y } => {
                each(Argument::Object(Some(seat)));
                each(Argument::Uint(serial));
                each(Argument::Int(x));
                each(Argument::Int(y));
            }
            protocol::xdg_shell::xdg_toplevel::Request::Move { seat, serial } => {
                each(Argument::Object(Some(seat)));
                each(Argument::Uint(serial));
            }
            protocol::xdg_shell::xdg_toplevel::Request::Resize {
                seat,
                serial,
                edges,
            } => {
                each(Argument::Object(Some(seat)));
                each(Argument::Uint(serial));
                each(Argument::Uint(edges));
            }
            protocol::xdg_shell::xdg_toplevel::Request::SetMaxSize { width, height } => {
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::xdg_shell::xdg_toplevel::Request::SetMinSize { width, height } => {
                each(Argument::Int(width));
                each(Argument::Int(height));
            }
            protocol::xdg_shell::xdg_toplevel::Request::SetMaximized => {}
            protocol::xdg_shell::xdg_toplevel::Request::UnsetMaximized => {}
            protocol::xdg_shell::xdg_toplevel::Request::SetFullscreen { output } => {
                each(Argument::Object(output));
            }
            protocol::xdg_shell::xdg_toplevel::Request::UnsetFullscreen => {}
            protocol::xdg_shell::xdg_toplevel::Request::SetMinimized => {}
        },
        "xdg_popup" => match request.read().expect("a request of its type") {
            protocol::xdg_shell::xdg_popup::Request::Destroy => {}
            protocol::xdg_shell::xdg_popup::Request::Grab { seat, serial } => {
                each(Argument::Object(Some(seat)));
                each(Argument::Uint(serial));
            }
            protocol::xdg_shell::xdg_popup::Request::Reposition { positioner, token } => {
                each(Argument::Object(Some(positioner)));
                each(Argument::Uint(token));
            }
        },
        _ => return false,
    }
    true
}

/// Sends an event, made as its type from its arguments in the protocol's order.
pub fn tell<C>(
    server: &mut Server<C>,
    object: ObjectId,
    event: (&str, u16),
    arguments: &[Sent<'_>],
) -> Result<(), NotSent> {
    match (event, arguments) {
        (
            ("wl_display", 0),
            [
                Argument::Object(Some(object_id)),
                Argument::Uint(code),
                Argument::Text(Some(message)),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_display::Event::Error {
                object_id: *object_id,
                code: *code,
                message,
            },
        ),
        (("wl_display", 1), [Argument::Uint(id)]) => server.tell(
            object,
            protocol::wayland::wl_display::Event::DeleteId { id: *id },
        ),
        (
            ("wl_registry", 0),
            [
                Argument::Uint(name),
                Argument::Text(Some(interface)),
                Argument::Uint(version),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_registry::Event::Global {
                name: *name,
                interface,
                version: *version,
            },
        ),
        (("wl_registry", 1), [Argument::Uint(name)]) => server.tell(
            object,
            protocol::wayland::wl_registry::Event::GlobalRemove { name: *name },
        ),
        (("wl_callback", 0), [Argument::Uint(callback_data)]) => server.tell(
            object,
            protocol::wayland::wl_callback::Event::Done {
                callback_data: *callback_data,
            },
        ),
        (("wl_shm", 0), [Argument::Uint(format)]) => server.tell(
            object,
            protocol::wayland::wl_shm::Event::Format { format: *format },
        ),
        (("wl_buffer", 0), []) => server.tell(object, protocol::wayland::wl_buffer::Event::Release),
        (("wl_data_offer", 0), [Argument::Text(Some(mime_type))]) => server.tell(
            object,
            protocol::wayland::wl_data_offer::Event::Offer { mime_type },
        ),
        (("wl_data_offer", 1), [Argument::Uint(source_actions)]) => server.tell(
            object,
            protocol::wayland::wl_data_offer::Event::SourceActions {
                source_actions: *source_actions,
            },
        ),
        (("wl_data_offer", 2), [Argument::Uint(dnd_action)]) => server.tell(
            object,
            protocol::wayland::wl_data_offer::Event::Action {
                dnd_action: *dnd_action,
            },
        ),
        (("wl_data_source", 0), [Argument::Text(mime_type)]) => server.tell(
            object,
            protocol::wayland::wl_data_source::Event::Target {
                mime_type: *mime_type,
            },
        ),
        (("wl_data_source", 1), [Argument::Text(Some(mime_type)), Argument::Descriptor(fd)]) => {
            server.tell(
                object,
                protocol::wayland::wl_data_source::Event::Send { mime_type, fd: *fd },
            )
        }
        (("wl_data_source", 2), []) => {
            server.tell(object, protocol::wayland::wl_data_source::Event::Cancelled)
        }
        (("wl_data_source", 3), []) => server.tell(
            object,
            protocol::wayland::wl_data_source::Event::DndDropPerformed,
        ),
        (("wl_data_source", 4), []) => server.tell(
            object,
            protocol::wayland::wl_data_source::Event::DndFinished,
        ),
        (("wl_data_source", 5), [Argument::Uint(dnd_action)]) => server.tell(
            object,
            protocol::wayland::wl_data_source::Event::Action {
                dnd_action: *dnd_action,
            },
        ),
        (("wl_data_device", 0), [Argument::NewObject(id)]) => server.tell(
            object,
            protocol::wayland::wl_data_device::Event::DataOffer { id: *id },
        ),
        (
            ("wl_data_device", 1),
            [
                Argument::Uint(serial),
                Argument::Object(Some(surface)),
                Argument::Fixed(x),
                Argument::Fixed(y),
                Argument::Object(id),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_data_device::Event::Enter {
                serial: *serial,
                surface: *surface,
                x: *x,
                y: *y,
                id: *id,
            },
        ),
        (("wl_data_device", 2), []) => {
            server.tell(object, protocol::wayland::wl_data_device::Event::Leave)
        }
        (("wl_data_device", 3), [Argument::Uint(time), Argument::Fixed(x), Argument::Fixed(y)]) => {
            server.tell(
                object,
                protocol::wayland::wl_data_device::Event::Motion {
                    time: *time,
                    x: *x,
                    y: *y,
                },
            )
        }
        (("wl_data_device", 4), []) => {
            server.tell(object, protocol::wayland::wl_data_device::Event::Drop)
        }
        (("wl_data_device", 5), [Argument::Object(id)]) => server.tell(
            object,
            protocol::wayland::wl_data_device::Event::Selection { id: *id },
        ),
        (("wl_shell_surface", 0), [Argument::Uint(serial)]) => server.tell(
            object,
            protocol::wayland::wl_shell_surface::Event::Ping { serial: *serial },
        ),
        (
            ("wl_shell_surface", 1),
            [
                Argument::Uint(edges),
                Argument::Int(width),
                Argument::Int(height),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_shell_surface::Event::Configure {
                edges: *edges,
                width: *width,
                height: *height,
            },
        ),
        (("wl_shell_surface", 2), []) => server.tell(
            object,
            protocol::wayland::wl_shell_surface::Event::PopupDone,
        ),
        (("wl_surface", 0), [Argument::Object(Some(output))]) => server.tell(
            object,
            protocol::wayland::wl_surface::Event::Enter { output: *output },
        ),
        (("wl_surface", 1), [Argument::Object(Some(output))]) => server.tell(
            object,
            protocol::wayland::wl_surface::Event::Leave { output: *output },
        ),
        (("wl_surface", 2), [Argument::Int(factor)]) => server.tell(
            object,
            protocol::wayland::wl_surface::Event::PreferredBufferScale { factor: *factor },
        ),
        (("wl_surface", 3), [Argument::Uint(transform)]) => server.tell(
            object,
            protocol::wayland::wl_surface::Event::PreferredBufferTransform {
                transform: *transform,
            },
        ),
        (("wl_seat", 0), [Argument::Uint(capabilities)]) => server.tell(
            object,
            protocol::wayland::wl_seat::Event::Capabilities {
                capabilities: *capabilities,
            },
        ),
        (("wl_seat", 1), [Argument::Text(Some(name))]) => {
            server.tell(object, protocol::wayland::wl_seat::Event::Name { name })
        }
        (
            ("wl_pointer", 0),
            [
                Argument::Uint(serial),
                Argument::Object(Some(surface)),
                Argument::Fixed(surface_x),
                Argument::Fixed(surface_y),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::Enter {
                serial: *serial,
                surface: *surface,
                surface_x: *surface_x,
                surface_y: *surface_y,
            },
        ),
        (("wl_pointer", 1), [Argument::Uint(serial), Argument::Object(Some(surface))]) => server
            .tell(
                object,
                protocol::wayland::wl_pointer::Event::Leave {
                    serial: *serial,
                    surface: *surface,
                },
            ),
        (
            ("wl_pointer", 2),
            [
                Argument::Uint(time),
                Argument::Fixed(surface_x),
                Argument::Fixed(surface_y),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::Motion {
                time: *time,
                surface_x: *surface_x,
                surface_y: *surface_y,
            },
        ),
        (
            ("wl_pointer", 3),
            [
                Argument::Uint(serial),
                Argument::Uint(time),
                Argument::Uint(button),
                Argument::Uint(state),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::Button {
                serial: *serial,
                time: *time,
                button: *button,
                state: *state,
            },
        ),
        (
            ("wl_pointer", 4),
            [
                Argument::Uint(time),
                Argument::Uint(axis),
                Argument::Fixed(value),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::Axis {
                time: *time,
                axis: *axis,
                value: *value,
            },
        ),
        (("wl_pointer", 5), []) => server.tell(object, protocol::wayland::wl_pointer::Event::Frame),
        (("wl_pointer", 6), [Argument::Uint(axis_source)]) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::AxisSource {
                axis_source: *axis_source,
            },
        ),
        (("wl_pointer", 7), [Argument::Uint(time), Argument::Uint(axis)]) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::AxisStop {
                time: *time,
                axis: *axis,
            },
        ),
        (("wl_pointer", 8), [Argument::Uint(axis), Argument::Int(discrete)]) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::AxisDiscrete {
                axis: *axis,
                discrete: *discrete,
            },
        ),
        (("wl_pointer", 9), [Argument::Uint(axis), Argument::Int(value120)]) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::AxisValue120 {
                axis: *axis,
                value120: *value120,
            },
        ),
        (("wl_pointer", 10), [Argument::Uint(axis), Argument::Uint(direction)]) => server.tell(
            object,
            protocol::wayland::wl_pointer::Event::AxisRelativeDirection {
                axis: *axis,
                direction: *direction,
            },
        ),
        (("wl_pointer", 11), [Argument::Fixed(surface_x), Argument::Fixed(surface_y)]) => server
            .tell(
                object,
                protocol::wayland::wl_pointer::Event::Warp {
                    surface_x: *surface_x,
                    surface_y: *surface_y,
                },
            ),
        (
            ("wl_keyboard", 0),
            [
                Argument::Uint(format),
                Argument::Descriptor(fd),
                Argument::Uint(size),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_keyboard::Event::Keymap {
                format: *format,
                fd: *fd,
                size: *size,
            },
        ),
        (
            ("wl_keyboard", 1),
            [
                Argument::Uint(serial),
                Argument::Object(Some(surface)),
                Argument::Array(keys),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_keyboard::Event::Enter {
                serial: *serial,
                surface: *surface,
                keys,
            },
        ),
        (("wl_keyboard", 2), [Argument::Uint(serial), Argument::Object(Some(surface))]) => server
            .tell(
                object,
                protocol::wayland::wl_keyboard::Event::Leave {
                    serial: *serial,
                    surface: *surface,
                },
            ),
        (
            ("wl_keyboard", 3),
            [
                Argument::Uint(serial),
                Argument::Uint(time),
                Argument::Uint(key),
                Argument::Uint(state),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_keyboard::Event::Key {
                serial: *serial,
                time: *time,
                key: *key,
                state: *state,
            },
        ),
        (
            ("wl_keyboard", 4),
            [
                Argument::Uint(serial),
                Argument::Uint(mods_depressed),
                Argument::Uint(mods_latched),
                Argument::Uint(mods_locked),
                Argument::Uint(group),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_keyboard::Event::Modifiers {
                serial: *serial,
                mods_depressed: *mods_depressed,
                mods_latched: *mods_latched,
                mods_locked: *mods_locked,
                group: *group,
            },
        ),
        (("wl_keyboard", 5), [Argument::Int(rate), Argument::Int(delay)]) => server.tell(
            object,
            protocol::wayland::wl_keyboard::Event::RepeatInfo {
                rate: *rate,
                delay: *delay,
            },
        ),
        (
            ("wl_touch", 0),
            [
                Argument::Uint(serial),
                Argument::Uint(time),
                Argument::Object(Some(surface)),
                Argument::Int(id),
                Argument::Fixed(x),
                Argument::Fixed(y),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_touch::Event::Down {
                serial: *serial,
                time: *time,
                surface: *surface,
                id: *id,
                x: *x,
                y: *y,
            },
        ),
        (
            ("wl_touch", 1),
            [
                Argument::Uint(serial),
                Argument::Uint(time),
                Argument::Int(id),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_touch::Event::Up {
                serial: *serial,
                time: *time,
                id: *id,
            },
        ),
        (
            ("wl_touch", 2),
            [
                Argument::Uint(time),
                Argument::Int(id),
                Argument::Fixed(x),
                Argument::Fixed(y),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_touch::Event::Motion {
                time: *time,
                id: *id,
                x: *x,
                y: *y,
            },
        ),
        (("wl_touch", 3), []) => server.tell(object, protocol::wayland::wl_touch::Event::Frame),
        (("wl_touch", 4), []) => server.tell(object, protocol::wayland::wl_touch::Event::Cancel),
        (
            ("wl_touch", 5),
            [
                Argument::Int(id),
                Argument::Fixed(major),
                Argument::Fixed(minor),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_touch::Event::Shape {
                id: *id,
                major: *major,
                minor: *minor,
            },
        ),
        (("wl_touch", 6), [Argument::Int(id), Argument::Fixed(orientation)]) => server.tell(
            object,
            protocol::wayland::wl_touch::Event::Orientation {
                id: *id,
                orientation: *orientation,
            },
        ),
        (
            ("wl_output", 0),
            [
                Argument::Int(x),
                Argument::Int(y),
                Argument::Int(physical_width),
                Argument::Int(physical_height),
                Argument::Int(subpixel),
                Argument::Text(Some(make)),
                Argument::Text(Some(model)),
                Argument::Int(transform),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_output::Event::Geometry {
                x: *x,
                y: *y,
                physical_width: *physical_width,
                physical_height: *physical_height,
                subpixel: *subpixel,
                make,
                model,
                transform: *transform,
            },
        ),
        (
            ("wl_output", 1),
            [
                Argument::Uint(flags),
                Argument::Int(width),
                Argument::Int(height),
                Argument::Int(refresh),
            ],
        ) => server.tell(
            object,
            protocol::wayland::wl_output::Event::Mode {
                flags: *flags,
                width: *width,
                height: *height,
                refresh: *refresh,
            },
        ),
        (("wl_output", 2), []) => server.tell(object, protocol::wayland::wl_output::Event::Done),
        (("wl_output", 3), [Argument::Int(factor)]) => server.tell(
            object,
            protocol::wayland::wl_output::Event::Scale { factor: *factor },
        ),
        (("wl_output", 4), [Argument::Text(Some(name))]) => {
            server.tell(object, protocol::wayland::wl_output::Event::Name { name })
        }
        (("wl_output", 5), [Argument::Text(Some(description))]) => server.tell(
            object,
            protocol::wayland::wl_output::Event::Description { description },
        ),
        (("xdg_wm_base", 0), [Argument::Uint(serial)]) => server.tell(
            object,
            protocol::xdg_shell::xdg_wm_base::Event::Ping { serial: *serial },
        ),
        (("xdg_surface", 0), [Argument::Uint(serial)]) => server.tell(
            object,
            protocol::xdg_shell::xdg_surface::Event::Configure { serial: *serial },
        ),
        (
            ("xdg_toplevel", 0),
            [
                Argument::Int(width),
                Argument::Int(height),
                Argument::Array(states),
            ],
        ) => server.tell(
            object,
            protocol::xdg_shell::xdg_toplevel::Event::Configure {
                width: *width,
                height: *height,
                states,
            },
        ),
        (("xdg_toplevel", 1), []) => {
            server.tell(object, protocol::xdg_shell::xdg_toplevel::Event::Close)
        }
        (("xdg_toplevel", 2), [Argument::Int(width), Argument::Int(height)]) => server.tell(
            object,
            protocol::xdg_shell::xdg_toplevel::Event::ConfigureBounds {
                width: *width,
                height: *height,
            },
        ),
        (("xdg_toplevel", 3), [Argument::Array(capabilities)]) => server.tell(
            object,
            protocol::xdg_shell::xdg_toplevel::Event::WmCapabilities { capabilities },
        ),
        (
            ("xdg_popup", 0),
            [
                Argument::Int(x),
                Argument::Int(y),
                Argument::Int(width),
                Argument::Int(height),
            ],
        ) => server.tell(
            object,
            protocol::xdg_shell::xdg_popup::Event::Configure {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            },
        ),
        (("xdg_popup", 1), []) => {
            server.tell(object, protocol::xdg_shell::xdg_popup::Event::PopupDone)
        }
        (("xdg_popup", 2), [Argument::Uint(token)]) => server.tell(
            object,
            protocol::xdg_shell::xdg_popup::Event::Repositioned { token: *token },
        ),
        _ => panic!("no such event: {event:?}, {arguments:?}"),
    }
}

/// What a number means, as the number of the meaning found.
pub type Reads = fn(u32, u32) -> Result<u32, u32>;

/// Every enumeration: its interface, its name, and what reads it.
pub const ENUMERATIONS: &[(&str, &str, Reads)] = &[
    ("wl_display", "error", |raw, version| {
        protocol::wayland::wl_display::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_shm_pool", "error", |raw, version| {
        protocol::wayland::wl_shm_pool::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_shm", "error", |raw, version| {
        protocol::wayland::wl_shm::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_shm", "format", |raw, version| {
        protocol::wayland::wl_shm::Format::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_data_offer", "error", |raw, version| {
        protocol::wayland::wl_data_offer::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_data_source", "error", |raw, version| {
        protocol::wayland::wl_data_source::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_data_device", "error", |raw, version| {
        protocol::wayland::wl_data_device::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_data_device_manager", "dnd_action", |raw, version| {
        protocol::wayland::wl_data_device_manager::DndAction::from_wire(raw, version)
            .map(|it| it.to_wire())
    }),
    ("wl_shell", "error", |raw, version| {
        protocol::wayland::wl_shell::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_shell_surface", "resize", |raw, version| {
        protocol::wayland::wl_shell_surface::Resize::from_wire(raw, version).map(|it| it.to_wire())
    }),
    ("wl_shell_surface", "transient", |raw, version| {
        protocol::wayland::wl_shell_surface::Transient::from_wire(raw, version)
            .map(|it| it.to_wire())
    }),
    ("wl_shell_surface", "fullscreen_method", |raw, version| {
        protocol::wayland::wl_shell_surface::FullscreenMethod::from_wire(raw, version)
            .map(|it| it as u32)
    }),
    ("wl_surface", "error", |raw, version| {
        protocol::wayland::wl_surface::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_seat", "capability", |raw, version| {
        protocol::wayland::wl_seat::Capability::from_wire(raw, version).map(|it| it.to_wire())
    }),
    ("wl_seat", "error", |raw, version| {
        protocol::wayland::wl_seat::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_pointer", "error", |raw, version| {
        protocol::wayland::wl_pointer::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_pointer", "button_state", |raw, version| {
        protocol::wayland::wl_pointer::ButtonState::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_pointer", "axis", |raw, version| {
        protocol::wayland::wl_pointer::Axis::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_pointer", "axis_source", |raw, version| {
        protocol::wayland::wl_pointer::AxisSource::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_pointer", "axis_relative_direction", |raw, version| {
        protocol::wayland::wl_pointer::AxisRelativeDirection::from_wire(raw, version)
            .map(|it| it as u32)
    }),
    ("wl_keyboard", "keymap_format", |raw, version| {
        protocol::wayland::wl_keyboard::KeymapFormat::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_keyboard", "key_state", |raw, version| {
        protocol::wayland::wl_keyboard::KeyState::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_output", "subpixel", |raw, version| {
        protocol::wayland::wl_output::Subpixel::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_output", "transform", |raw, version| {
        protocol::wayland::wl_output::Transform::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_output", "mode", |raw, version| {
        protocol::wayland::wl_output::Mode::from_wire(raw, version).map(|it| it.to_wire())
    }),
    ("wl_subcompositor", "error", |raw, version| {
        protocol::wayland::wl_subcompositor::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_subsurface", "error", |raw, version| {
        protocol::wayland::wl_subsurface::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("wl_fixes", "error", |raw, version| {
        protocol::wayland::wl_fixes::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_wm_base", "error", |raw, version| {
        protocol::xdg_shell::xdg_wm_base::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_positioner", "error", |raw, version| {
        protocol::xdg_shell::xdg_positioner::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_positioner", "anchor", |raw, version| {
        protocol::xdg_shell::xdg_positioner::Anchor::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_positioner", "gravity", |raw, version| {
        protocol::xdg_shell::xdg_positioner::Gravity::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_positioner", "constraint_adjustment", |raw, version| {
        protocol::xdg_shell::xdg_positioner::ConstraintAdjustment::from_wire(raw, version)
            .map(|it| it.to_wire())
    }),
    ("xdg_surface", "error", |raw, version| {
        protocol::xdg_shell::xdg_surface::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_toplevel", "error", |raw, version| {
        protocol::xdg_shell::xdg_toplevel::Error::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_toplevel", "resize_edge", |raw, version| {
        protocol::xdg_shell::xdg_toplevel::ResizeEdge::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_toplevel", "state", |raw, version| {
        protocol::xdg_shell::xdg_toplevel::State::from_wire(raw, version).map(|it| it as u32)
    }),
    ("xdg_toplevel", "wm_capabilities", |raw, version| {
        protocol::xdg_shell::xdg_toplevel::WmCapabilities::from_wire(raw, version)
            .map(|it| it as u32)
    }),
    ("xdg_popup", "error", |raw, version| {
        protocol::xdg_shell::xdg_popup::Error::from_wire(raw, version).map(|it| it as u32)
    }),
];
