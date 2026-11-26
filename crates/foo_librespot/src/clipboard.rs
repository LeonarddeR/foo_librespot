//! Copying Spotify links to the clipboard.

use std::fmt::Display;
use std::sync::OnceLock;

use foxide2k::console;
#[cfg(not(test))]
use foxide2k::host::host;

use crate::errors::report_failure;

/// Puts text on the clipboard.
pub trait Clipboard: Send + Sync {
	fn set_text(&self, text: &str) -> Result<(), String>;
}

/// The Windows clipboard, owned by foobar2000's main window.
#[cfg(not(test))]
struct WindowsClipboard;

#[cfg(not(test))]
impl Clipboard for WindowsClipboard {
	fn set_text(&self, text: &str) -> Result<(), String> {
		foxide2k_ui::clipboard::set_text(host().main_window(), text).map_err(|error| error.message)
	}
}

static CLIPBOARD: OnceLock<Box<dyn Clipboard>> = OnceLock::new();

/// The clipboard in use: the Windows clipboard.
#[cfg(not(test))]
fn clipboard() -> &'static dyn Clipboard {
	CLIPBOARD.get_or_init(|| Box::new(WindowsClipboard)).as_ref()
}

/// The clipboard the test installed. Panics when it installed none.
#[cfg(test)]
fn clipboard() -> &'static dyn Clipboard {
	CLIPBOARD
		.get()
		.expect("no clipboard installed: call crate::testing::installed_clipboard() first")
		.as_ref()
}

/// Makes `clipboard()` return `fake` in this test process.
#[cfg(test)]
pub fn install(fake: Box<dyn Clipboard>) {
	assert!(CLIPBOARD.set(fake).is_ok(), "a clipboard was already in use");
}

/// Copies `links`, one per line, and says in the console that the `noun` link of `subject`, or
/// the links of `subject`, were copied. A failure goes to [`report_copy_failure`].
pub fn copy_links(links: &[String], noun: &str, subject: &str) {
	let several = links.len() > 1;
	match clipboard().set_text(&links.join("\r\n")) {
		Ok(()) => {
			console::print(&format!("foo_librespot: copied {}", the_links(noun, subject, several)));
		}
		Err(why) => report_copy_failure(noun, subject, several, &why),
	}
}

/// Says in the console and in an error popup that the `noun` link of `subject`, or the links of
/// `subject` when `several`, can't be copied, and why.
pub fn report_copy_failure(noun: &str, subject: &str, several: bool, why: &dyn Display) {
	let title = if several {
		"Can't copy these links".to_owned()
	} else {
		format!("Can't copy this {noun}'s link")
	};
	report_failure(
		&format!("can't copy {}", the_links(noun, subject, several)),
		&title,
		subject,
		why,
	);
}

/// "the links of `subject`" when `several`, else "the `noun` link of `subject`".
fn the_links(noun: &str, subject: &str, several: bool) -> String {
	if several {
		format!("the links of {subject}")
	} else {
		format!("the {noun} link of {subject}")
	}
}

#[cfg(test)]
mod tests {
	use foxide2k::popup::PopupIcon;

	use super::copy_links;
	use crate::testing::{ALBUM_ID, getty_track, installed_api, installed_clipboard, other_track};

	fn album() -> String {
		format!("https://open.spotify.com/album/{ALBUM_ID}")
	}

	#[test]
	fn one_link_is_copied_and_named_in_the_console() {
		let api = installed_api();
		let clipboard = installed_clipboard();
		copy_links(&[album()], "album", "In Christ Alone");
		assert_eq!(clipboard.texts(), [album()]);
		assert_eq!(
			api.console_lines(),
			["foo_librespot: copied the album link of In Christ Alone"]
		);
	}

	#[test]
	fn several_links_go_on_separate_lines() {
		let api = installed_api();
		let clipboard = installed_clipboard();
		let (first, second) = (getty_track().web_url(), other_track().web_url());
		copy_links(&[first.clone(), second.clone()], "track", "2 tracks");
		assert_eq!(clipboard.texts(), [format!("{first}\r\n{second}")]);
		assert_eq!(api.console_lines(), ["foo_librespot: copied the links of 2 tracks"]);
	}

	#[test]
	fn a_clipboard_that_refuses_says_why() {
		let api = installed_api();
		let clipboard = installed_clipboard();
		clipboard.fail_with("the clipboard is busy");
		copy_links(&[album()], "album", "In Christ Alone");
		assert_eq!(
			api.console_lines(),
			["foo_librespot: can't copy the album link of In Christ Alone: the clipboard is busy"]
		);
		assert_eq!(
			api.popups(),
			[(
				"Can't copy this album's link".to_owned(),
				"In Christ Alone\n\nthe clipboard is busy.".to_owned(),
				PopupIcon::Error
			)]
		);
		assert!(clipboard.texts().is_empty());
	}

	#[test]
	fn several_links_that_cant_be_copied_say_these_links() {
		let api = installed_api();
		let clipboard = installed_clipboard();
		clipboard.fail_with("the clipboard is busy");
		copy_links(&[getty_track().web_url(), other_track().web_url()], "track", "2 tracks");
		assert_eq!(
			api.console_lines(),
			["foo_librespot: can't copy the links of 2 tracks: the clipboard is busy"]
		);
		assert_eq!(
			api.popups(),
			[(
				"Can't copy these links".to_owned(),
				"2 tracks\n\nthe clipboard is busy.".to_owned(),
				PopupIcon::Error
			)]
		);
	}
}
