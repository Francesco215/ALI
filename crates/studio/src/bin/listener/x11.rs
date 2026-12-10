use std::os::fd::AsRawFd as _;
use std::os::unix::net::UnixListener;

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};

use super::{OverlayProcess, Result};

pub(super) fn listen(stop: UnixListener, overlay: &mut OverlayProcess<'_>) -> Result<()> {
    let (x11, screen) = x11rb::connect(None)?;
    let setup = x11.setup();
    let root = setup.roots[screen].root;
    let start = setup.min_keycode;
    let count = setup.max_keycode - start + 1;
    let map = x11.get_keyboard_mapping(start, count)?.reply()?;
    let per_key = usize::from(map.keysyms_per_keycode);
    if per_key == 0 {
        return Err("Couldn't find K on this keyboard.".into());
    }
    let code = |keysym| {
        map.keysyms
            .chunks_exact(per_key)
            .position(|row| row.contains(&keysym))
            .map(|index| start + index as u8)
    };
    let key = code(0x006b).ok_or("Couldn't find K on this keyboard.")?;
    let mods = x11.get_modifier_mapping()?.reply()?;
    let num_lock = code(0xff7f)
        .and_then(|code| {
            let per_mod = mods.keycodes.len() / 8;
            if per_mod == 0 {
                return None;
            }
            mods.keycodes
                .chunks_exact(per_mod)
                .position(|keys| keys.contains(&code))
                .map(|index| ModMask::from(1_u16 << index))
        })
        .unwrap_or_default();
    let locks = [
        ModMask::default(),
        ModMask::LOCK,
        num_lock,
        num_lock | ModMask::LOCK,
    ];
    for (i, lock) in locks.iter().enumerate() {
        if locks[..i].contains(lock) {
            continue;
        }
        x11.grab_key(
            false,
            root,
            ModMask::CONTROL | ModMask::M1 | *lock,
            key,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )?
        .check()
        .map_err(|_| "Ctrl + Alt + K is already in use.")?;
    }
    x11.flush()?;

    let mut descriptors = [
        libc::pollfd {
            fd: x11.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: stop.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        while let Some(event) = x11.poll_for_event()? {
            if matches!(event, Event::KeyPress(press) if press.detail == key) {
                overlay.show();
            }
        }
        // SAFETY: both descriptors and their owners stay live throughout poll.
        if unsafe {
            libc::poll(
                descriptors.as_mut_ptr(),
                descriptors.len() as libc::nfds_t,
                -1,
            )
        } < 0
        {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if descriptors[1].revents != 0 {
            return Ok(());
        }
        if descriptors[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err("The desktop session ended.".into());
        }
    }
}
