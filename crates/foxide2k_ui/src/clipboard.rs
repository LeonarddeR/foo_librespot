//! Text on the Windows clipboard.

use std::time::Duration;

use crate::bindings::Windows::Win32::{
	CF_UNICODETEXT, CloseClipboard, EmptyClipboard, GMEM_MOVEABLE, GlobalAlloc, GlobalFree,
	GlobalLock, GlobalUnlock, HWND, OpenClipboard, SetClipboardData,
};
use crate::error::{Error, Result};
use crate::wide;

/// How many times [`set_text`] tries to open the clipboard.
const ATTEMPTS: u32 = 5;
/// The pause between two tries to open the clipboard.
const PAUSE: Duration = Duration::from_millis(20);

/// Replaces the clipboard's contents with `text`, as Unicode text owned by window `owner`.
pub fn set_text(owner: isize, text: &str) -> Result<()> {
	open(HWND(owner as _))?;
	let copied = copy(text);
	unsafe {
		let _ = CloseClipboard();
	}
	copied.map_err(|error| Error { message: format!("can't copy to the clipboard: {error}") })
}

/// Opens the clipboard for `owner`, trying [`ATTEMPTS`] times, [`PAUSE`] apart.
fn open(owner: HWND) -> Result<()> {
	let mut attempts = 1;
	while !unsafe { OpenClipboard(Some(owner)) }.as_bool() {
		if attempts == ATTEMPTS {
			let error = std::io::Error::last_os_error();
			return Err(Error { message: format!("can't open the clipboard: {error}") });
		}
		attempts += 1;
		std::thread::sleep(PAUSE);
	}
	Ok(())
}

/// Empties the open clipboard and puts `text` on it. The block holding the text is freed only
/// when the clipboard doesn't take it.
fn copy(text: &str) -> std::io::Result<()> {
	if !unsafe { EmptyClipboard() }.as_bool() {
		return Err(std::io::Error::last_os_error());
	}
	let text = wide(text);
	let block = unsafe { GlobalAlloc(GMEM_MOVEABLE.cast_unsigned(), size_of_val(text.as_slice())) };
	if block.0.is_null() {
		return Err(std::io::Error::last_os_error());
	}
	let memory = unsafe { GlobalLock(block) };
	if memory.is_null() {
		let error = std::io::Error::last_os_error();
		unsafe { GlobalFree(block) };
		return Err(error);
	}
	unsafe {
		std::ptr::copy_nonoverlapping(text.as_ptr(), memory.cast::<u16>(), text.len());
		let _ = GlobalUnlock(block);
	}
	if unsafe { SetClipboardData(CF_UNICODETEXT.cast_unsigned(), Some(block)) }.0.is_null() {
		let error = std::io::Error::last_os_error();
		unsafe { GlobalFree(block) };
		return Err(error);
	}
	Ok(())
}
