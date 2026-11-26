//! Windows made from [`DialogTemplate`]s, driven by a Rust [`DialogHandler`].
//!
//! The dialog procedure is `extern "system"` and must never unwind into user32: every handler
//! call runs inside `catch_unwind`, and a panic is reported as a `tracing` error.

use std::any::Any;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

use windows_core::{PCWSTR, PWSTR};

use crate::bindings::Windows::Win32::{
	BM_GETCHECK, BM_SETCHECK, BST_CHECKED, BST_UNCHECKED, CB_ADDSTRING, CB_GETCOUNT, CB_GETCURSEL,
	CB_GETLBTEXT, CB_GETLBTEXTLEN, CB_RESETCONTENT, CB_SETCURSEL, CB_SETEDITSEL,
	CreateDialogIndirectParamW, DWLP_MSGRESULT, DestroyWindow, EnableWindow, GWL_STYLE,
	GetClientRect, GetDlgCtrlID, GetDlgItem, GetFocus, GetNextDlgTabItem, GetSystemMetrics,
	GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HWND, ICC_LISTVIEW_CLASSES,
	INITCOMMONCONTROLSEX, InitCommonControlsEx, IsChild, IsWindow, IsWindowEnabled, LB_ADDSTRING,
	LB_GETCOUNT, LB_GETCURSEL, LB_GETTEXT, LB_GETTEXTLEN, LB_RESETCONTENT, LB_SETCURSEL, LPARAM,
	LVCF_SUBITEM, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED,
	LVIS_STATEIMAGEMASK, LVITEMW, LVM_DELETEALLITEMS, LVM_ENSUREVISIBLE, LVM_GETCOLUMNW,
	LVM_GETEXTENDEDLISTVIEWSTYLE, LVM_GETITEMCOUNT, LVM_GETITEMSTATE, LVM_GETITEMTEXTW,
	LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE,
	LVM_SETITEMSTATE, LVM_SETITEMTEXTW, LVNI_ALL, LVNI_SELECTED, LVS_EX_CHECKBOXES,
	LVS_EX_FULLROWSELECT, NMHDR, PostMessageW, RECT, SM_CXVSCROLL, SW_HIDE, SW_SHOW, SW_SHOWNA,
	SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, ShowWindow, WM_APP,
	WM_COMMAND, WM_INITDIALOG, WM_NCDESTROY, WM_NEXTDLGCTL, WM_NOTIFY, WPARAM, WS_VISIBLE,
};
use crate::error::{Error, Result};
use crate::template::{ControlClass, DialogTemplate};
use crate::wide;

/// `DWLP_USER` on 64-bit Windows: after the message result and the dialog procedure.
const DWLP_USER: i32 = DWLP_MSGRESULT + 16;
/// Asks the dialog to call [`DialogHandler::refresh`]; see [`RefreshPoster`].
const WM_REFRESH: u32 = WM_APP as u32 + 1;
const INIT: u32 = WM_INITDIALOG as u32;
const COMMAND: u32 = WM_COMMAND as u32;
const NOTIFY: u32 = WM_NOTIFY as u32;
const NC_DESTROY: u32 = WM_NCDESTROY as u32;
/// The extended list view styles of a checkable list: a checkbox on each row, and a click
/// anywhere on a row selects it.
const CHECK_LIST_STYLES: i32 = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT;

/// What a dialog does with its messages. Every call runs on the thread that made the dialog.
/// A test can reach a dialog's handler, as its own type, through `testing::with_handler`.
pub trait DialogHandler: Any {
	/// The dialog's controls exist. Returns the control to focus first, or `None` to leave
	/// focus where it is, as a preferences page must.
	fn init(&mut self, dialog: &Dialog) -> Option<u16>;
	/// A control sent `WM_COMMAND`; `id` 2 is `IDCANCEL`, which Escape and the close box send.
	fn command(&mut self, dialog: &Dialog, id: u16, notification: u16);
	/// A [`RefreshPoster`] asked for the dialog to be brought up to date.
	fn refresh(&mut self, dialog: &Dialog);
	/// A control sent `WM_NOTIFY`, as a list view does with
	/// [`NM_DBLCLK`](crate::notify::NM_DBLCLK) when a row is double clicked. A notification that
	/// arrives while the handler is busy, such as the ones a list view sends while the handler
	/// adds rows to it, doesn't reach it. Does nothing unless a dialog needs it.
	fn notify(&mut self, _dialog: &Dialog, _id: u16, _code: i32) {}
}

/// A dialog window. Copyable; using it after the window is gone does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dialog(isize);

impl Dialog {
	fn raw(self) -> HWND {
		HWND(self.0 as _)
	}

	pub(crate) fn control(self, id: u16) -> HWND {
		unsafe { GetDlgItem(Some(self.raw()), i32::from(id)) }
	}

	pub const fn hwnd(&self) -> isize {
		self.0
	}

	/// Wraps the handle of a dialog this crate made, passed around as a plain `isize`.
	pub const fn from_hwnd(hwnd: isize) -> Self {
		Self(hwnd)
	}

	/// Moves keyboard focus to control `id`, the way the dialog manager does for Tab.
	pub fn focus(&self, id: u16) {
		let control = self.control(id);
		unsafe {
			SendMessageW(self.raw(), WM_NEXTDLGCTL as u32, WPARAM(control.0 as usize), LPARAM(1))
		};
	}

	pub fn set_text(&self, id: u16, text: &str) {
		set_window_text(self.control(id), text);
	}

	pub fn text(&self, id: u16) -> String {
		window_text(self.control(id))
	}

	/// Sets the dialog's own caption.
	pub fn set_title(&self, text: &str) {
		set_window_text(self.raw(), text);
	}

	/// The dialog's own caption.
	pub fn title(&self) -> String {
		window_text(self.raw())
	}

	pub fn enable(&self, id: u16, enabled: bool) {
		unsafe {
			let _ = EnableWindow(self.control(id), enabled);
		}
	}

	pub fn is_enabled(&self, id: u16) -> bool {
		unsafe { IsWindowEnabled(self.control(id)) }.as_bool()
	}

	/// Shows or hides a control, without activating anything. Tab skips hidden controls.
	pub fn set_visible(&self, id: u16, visible: bool) {
		unsafe {
			let _ = ShowWindow(self.control(id), if visible { SW_SHOWNA } else { SW_HIDE });
		}
	}

	/// Whether the control itself is shown, even while its dialog is hidden.
	pub fn is_visible(&self, id: u16) -> bool {
		let style = unsafe { GetWindowLongPtrW(self.control(id), GWL_STYLE) };
		style & WS_VISIBLE as isize != 0
	}

	pub fn combo_add(&self, id: u16, text: &str) {
		let text = wide(text);
		unsafe {
			SendMessageW(
				self.control(id),
				CB_ADDSTRING as u32,
				WPARAM(0),
				LPARAM(text.as_ptr() as isize),
			);
		}
	}

	pub fn combo_select(&self, id: u16, index: usize) {
		unsafe { SendMessageW(self.control(id), CB_SETCURSEL as u32, WPARAM(index), LPARAM(0)) };
	}

	/// The selected item, or `None` when nothing is selected.
	pub fn combo_selection(&self, id: u16) -> Option<usize> {
		let selected =
			unsafe { SendMessageW(self.control(id), CB_GETCURSEL as u32, WPARAM(0), LPARAM(0)) };
		usize::try_from(selected.0).ok()
	}

	/// Empties combo box `id`'s drop-down list. An editable combo box's own text is emptied too.
	pub fn combo_clear(&self, id: u16) {
		self.send(id, CB_RESETCONTENT, 0, 0);
	}

	/// The text of every item in combo box `id`'s drop-down list, in order.
	pub fn combo_texts(&self, id: u16) -> Vec<String> {
		let count = usize::try_from(self.send(id, CB_GETCOUNT, 0, 0)).unwrap_or(0);
		(0..count).map(|index| self.item_text(id, index, CB_GETLBTEXTLEN, CB_GETLBTEXT)).collect()
	}

	/// Selects all of editable combo box `id`'s text, so that typing replaces it.
	pub fn select_all_text(&self, id: u16) {
		// The start in the low word, the end in the high word; an end of -1 is the end of the text.
		self.send(id, CB_SETEDITSEL, 0, 0xFFFF_0000);
	}

	/// Sends `message` to control `id` and returns its answer.
	fn send(self, id: u16, message: i32, wparam: usize, lparam: isize) -> isize {
		unsafe {
			SendMessageW(self.control(id), message.cast_unsigned(), WPARAM(wparam), LPARAM(lparam))
		}
		.0
	}

	/// The text of item `index` of a list box, or of a combo box's drop-down list, read with the
	/// message that answers its `length` and the one that copies its `text`. An empty string
	/// when there is no such item.
	fn item_text(self, id: u16, index: usize, length: i32, text: i32) -> String {
		let Ok(length) = usize::try_from(self.send(id, length, index, 0)) else {
			return String::new();
		};
		let mut buffer = vec![0u16; length + 1];
		let copied = self.send(id, text, index, buffer.as_mut_ptr() as isize);
		String::from_utf16_lossy(&buffer[..usize::try_from(copied).unwrap_or(0)])
	}

	pub fn list_clear(&self, id: u16) {
		self.send(id, LB_RESETCONTENT, 0, 0);
	}

	pub fn list_add(&self, id: u16, text: &str) {
		let text = wide(text);
		self.send(id, LB_ADDSTRING, 0, text.as_ptr() as isize);
	}

	pub fn list_select(&self, id: u16, index: usize) {
		self.send(id, LB_SETCURSEL, index, 0);
	}

	/// The selected item, or `None` when nothing is selected.
	pub fn list_selection(&self, id: u16) -> Option<usize> {
		usize::try_from(self.send(id, LB_GETCURSEL, 0, 0)).ok()
	}

	pub fn list_count(&self, id: u16) -> usize {
		usize::try_from(self.send(id, LB_GETCOUNT, 0, 0)).unwrap_or(0)
	}

	/// The text of item `index`, or an empty string when there is no such item.
	pub fn list_text(&self, id: u16, index: usize) -> String {
		self.item_text(id, index, LB_GETTEXTLEN, LB_GETTEXT)
	}

	/// The text of every item, in order.
	pub fn list_texts(&self, id: u16) -> Vec<String> {
		(0..self.list_count(id)).map(|index| self.list_text(id, index)).collect()
	}

	/// Makes list view `id` a list of rows with a checkbox each, in one column as wide as the
	/// list less a vertical scroll bar. Clicking anywhere on a row selects it. Call it once,
	/// before adding rows.
	pub fn check_list_init(&self, id: u16) {
		self.add_list_styles(id, CHECK_LIST_STYLES);
		self.insert_column(id, 0, "", self.column_room(id));
	}

	/// Whether list view `id` is set up as [`check_list_init`](Self::check_list_init) sets it
	/// up: a checkbox on each row, and a click anywhere on a row selects it.
	pub fn is_check_list(&self, id: u16) -> bool {
		const STYLES: isize = CHECK_LIST_STYLES as isize;
		self.send(id, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0) & STYLES == STYLES
	}

	pub fn check_list_clear(&self, id: u16) {
		self.send(id, LVM_DELETEALLITEMS, 0, 0);
	}

	/// Adds a row after the last one, checked or not.
	pub fn check_list_add(&self, id: u16, text: &str, checked: bool) {
		if let Some(index) = self.append_row(id, text) {
			self.set_row_checked(id, index, checked);
		}
	}

	pub fn check_list_count(&self, id: u16) -> usize {
		self.row_count(id)
	}

	/// The text of row `index`, or an empty string when there is no such row.
	pub fn check_list_text(&self, id: u16, index: usize) -> String {
		self.cell_text(id, index, 0)
	}

	/// The text of every row, in order.
	pub fn check_list_texts(&self, id: u16) -> Vec<String> {
		(0..self.check_list_count(id)).map(|index| self.check_list_text(id, index)).collect()
	}

	/// Whether row `index` is checked: its state image is the second, the checked box.
	pub fn is_row_checked(&self, id: u16, index: usize) -> bool {
		self.send(id, LVM_GETITEMSTATE, index, LVIS_STATEIMAGEMASK as isize) >> 12 == 2
	}

	pub fn set_row_checked(&self, id: u16, index: usize, checked: bool) {
		let image: u32 = if checked { 2 } else { 1 };
		self.set_row_state(id, index, image << 12, LVIS_STATEIMAGEMASK as u32);
	}

	/// The selected row, or `None` when no row is selected.
	pub fn check_list_selection(&self, id: u16) -> Option<usize> {
		self.next_selected(id, None)
	}

	/// Selects row `index`, makes it the row the arrow keys and Space act on, and scrolls the
	/// list until the whole row is in view.
	pub fn check_list_select(&self, id: u16, index: usize) {
		self.select_row(id, index);
	}

	/// Makes list view `id` a list of rows in columns, one column for each of `columns`: its
	/// header text, and its share of the list's width less a vertical scroll bar, in percent.
	/// Clicking anywhere on a row selects it. Call it once, before adding rows.
	pub fn report_init(&self, id: u16, columns: &[(&str, u16)]) {
		self.add_list_styles(id, LVS_EX_FULLROWSELECT);
		let room = self.column_room(id);
		for (index, &(title, share)) in columns.iter().enumerate() {
			self.insert_column(id, index, title, room * i32::from(share) / 100);
		}
	}

	/// The header text of every column, in order.
	pub fn report_columns(&self, id: u16) -> Vec<String> {
		(0..).map_while(|index| self.column_title(id, index)).collect()
	}

	pub fn report_clear(&self, id: u16) {
		self.send(id, LVM_DELETEALLITEMS, 0, 0);
	}

	/// Adds a row after the last one. The first of `cells` is the row's text, in the first
	/// column, and the others fill the later columns in order.
	pub fn report_add(&self, id: u16, cells: &[&str]) {
		let Some(row) = self.append_row(id, cells.first().copied().unwrap_or_default()) else {
			return;
		};
		for (column, text) in cells.iter().enumerate().skip(1) {
			let mut text = wide(text);
			let cell = LVITEMW {
				iSubItem: i32::try_from(column).unwrap_or(i32::MAX),
				pszText: PWSTR(text.as_mut_ptr()),
				..LVITEMW::default()
			};
			self.send(id, LVM_SETITEMTEXTW, row, (&raw const cell) as isize);
		}
	}

	pub fn report_count(&self, id: u16) -> usize {
		self.row_count(id)
	}

	/// The text of every column of row `index`, in order. The texts are empty when there is no
	/// such row.
	pub fn report_row(&self, id: u16, index: usize) -> Vec<String> {
		let columns = self.report_columns(id).len();
		(0..columns).map(|column| self.cell_text(id, index, column)).collect()
	}

	/// The selected rows, in ascending order.
	pub fn report_selected(&self, id: u16) -> Vec<usize> {
		let first = self.next_selected(id, None);
		std::iter::successors(first, |&row| self.next_selected(id, Some(row))).collect()
	}

	/// Selects row `index` and no other, makes it the row the arrow keys act on, and scrolls
	/// the list until the whole row is in view. Keyboard focus stays where it is.
	pub fn report_select_only(&self, id: u16, index: usize) {
		// Row -1 stands for every row.
		self.set_row_state(id, usize::MAX, 0, LVIS_SELECTED.cast_unsigned());
		self.select_row(id, index);
	}

	/// Turns on the extended list view `styles` of list view `id`, leaving its others as they
	/// are.
	fn add_list_styles(self, id: u16, styles: i32) {
		let mask = styles.cast_unsigned() as usize;
		self.send(id, LVM_SETEXTENDEDLISTVIEWSTYLE, mask, styles as isize);
	}

	/// The width list view `id`'s columns share: its client width less room for the vertical
	/// scroll bar a long list gets, so that it never needs a horizontal one.
	fn column_room(self, id: u16) -> i32 {
		let mut client = RECT::default();
		unsafe {
			let _ = GetClientRect(self.control(id), &raw mut client);
		}
		client.right - unsafe { GetSystemMetrics(SM_CXVSCROLL) }
	}

	/// Adds column `index`, `width` pixels wide, with `title` as its header text.
	fn insert_column(self, id: u16, index: usize, title: &str, width: i32) {
		let mut title = wide(title);
		let column = LVCOLUMNW {
			mask: (LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM).cast_unsigned(),
			cx: width,
			pszText: PWSTR(title.as_mut_ptr()),
			iSubItem: i32::try_from(index).unwrap_or(i32::MAX),
			..LVCOLUMNW::default()
		};
		self.send(id, LVM_INSERTCOLUMNW, index, (&raw const column) as isize);
	}

	/// The header text of column `index`, or `None` when there is no such column.
	fn column_title(self, id: u16, index: usize) -> Option<String> {
		let mut found = false;
		let title = read_growing(|buffer| {
			let mut column = LVCOLUMNW {
				mask: LVCF_TEXT.cast_unsigned(),
				pszText: PWSTR(buffer.as_mut_ptr()),
				cchTextMax: i32::try_from(buffer.len()).unwrap_or(i32::MAX),
				..LVCOLUMNW::default()
			};
			found = self.send(id, LVM_GETCOLUMNW, index, (&raw mut column) as isize) != 0;
			// The text arrives NUL-terminated, without its length.
			buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len())
		});
		found.then_some(title)
	}

	/// Adds a row with `text` after the last one, and answers its index.
	fn append_row(self, id: u16, text: &str) -> Option<usize> {
		let mut text = wide(text);
		let row = LVITEMW {
			mask: LVIF_TEXT as u32,
			// Past the last row: the list view appends the row and answers its index.
			iItem: i32::MAX,
			pszText: PWSTR(text.as_mut_ptr()),
			..LVITEMW::default()
		};
		usize::try_from(self.send(id, LVM_INSERTITEMW, 0, (&raw const row) as isize)).ok()
	}

	fn row_count(self, id: u16) -> usize {
		usize::try_from(self.send(id, LVM_GETITEMCOUNT, 0, 0)).unwrap_or(0)
	}

	/// The text of row `row` in column `column`, or an empty string when there is no such row.
	fn cell_text(self, id: u16, row: usize, column: usize) -> String {
		read_growing(|buffer| {
			let mut cell = LVITEMW {
				iSubItem: i32::try_from(column).unwrap_or(i32::MAX),
				pszText: PWSTR(buffer.as_mut_ptr()),
				cchTextMax: i32::try_from(buffer.len()).unwrap_or(i32::MAX),
				..LVITEMW::default()
			};
			let copied = self.send(id, LVM_GETITEMTEXTW, row, (&raw mut cell) as isize);
			usize::try_from(copied).unwrap_or(0)
		})
	}

	/// The first selected row after row `after`, or from the first row when `after` is `None`.
	fn next_selected(self, id: u16, after: Option<usize>) -> Option<usize> {
		// A search after row -1 starts at the first row; LVNI_ALL searches by index, so the rows
		// come in order.
		let start = after.unwrap_or(usize::MAX);
		let flags = (LVNI_ALL | LVNI_SELECTED) as isize;
		let row = usize::try_from(self.send(id, LVM_GETNEXTITEM, start, flags)).ok()?;
		// A control that is gone or isn't a list view answers 0 every time. Only an existing row
		// after `after` counts, so a search from row to row always ends.
		(row < self.row_count(id) && after.is_none_or(|after| row > after)).then_some(row)
	}

	/// Selects row `index`, makes it the row the arrow keys act on, and scrolls the list until
	/// the whole row is in view.
	fn select_row(self, id: u16, index: usize) {
		let state = (LVIS_SELECTED | LVIS_FOCUSED) as u32;
		self.set_row_state(id, index, state, state);
		// An lParam of FALSE asks for the whole row, not just part of it.
		self.send(id, LVM_ENSUREVISIBLE, index, 0);
	}

	/// Sets the bits of row `index`'s state that `mask` names.
	fn set_row_state(self, id: u16, index: usize, state: u32, mask: u32) {
		let row = LVITEMW { state, stateMask: mask, ..LVITEMW::default() };
		self.send(id, LVM_SETITEMSTATE, index, (&raw const row) as isize);
	}

	pub fn is_checked(&self, id: u16) -> bool {
		let state =
			unsafe { SendMessageW(self.control(id), BM_GETCHECK as u32, WPARAM(0), LPARAM(0)) };
		state.0 == BST_CHECKED as isize
	}

	pub fn set_checked(&self, id: u16, checked: bool) {
		let state = if checked { BST_CHECKED as usize } else { BST_UNCHECKED as usize };
		unsafe { SendMessageW(self.control(id), BM_SETCHECK as u32, WPARAM(state), LPARAM(0)) };
	}

	/// The ids of the controls Tab visits, starting at the first tab stop. Disabled controls
	/// are skipped, as Tab skips them.
	pub fn tab_order(&self) -> Vec<u16> {
		let first = unsafe { GetNextDlgTabItem(self.raw(), None, false) };
		let mut order = Vec::new();
		let mut current = first;
		while !current.0.is_null() && order.len() < 256 {
			order.push(u16::try_from(unsafe { GetDlgCtrlID(current) }).unwrap_or(0));
			current = unsafe { GetNextDlgTabItem(self.raw(), Some(current), false) };
			if current == first {
				break;
			}
		}
		order
	}

	/// The id of the control in this dialog that has keyboard focus.
	pub fn focused(&self) -> Option<u16> {
		let focus = unsafe { GetFocus() };
		if focus.0.is_null() {
			return None;
		}
		let id = u16::try_from(unsafe { GetDlgCtrlID(focus) }).ok()?;
		(self.control(id) == focus).then_some(id)
	}

	/// Whether control `id`, or a window inside it, has keyboard focus. An editable combo box
	/// gives focus to the edit control inside it, which [`focused`](Self::focused) doesn't name.
	pub fn has_focus_within(&self, id: u16) -> bool {
		let (control, focus) = (self.control(id), unsafe { GetFocus() });
		!control.0.is_null()
			&& !focus.0.is_null()
			&& (focus == control || unsafe { IsChild(control, focus) }.as_bool())
	}

	pub fn is_alive(&self) -> bool {
		unsafe { IsWindow(Some(self.raw())) }.as_bool()
	}

	/// Shows a top-level dialog.
	pub fn show(&self) {
		unsafe {
			let _ = ShowWindow(self.raw(), SW_SHOW);
		}
	}

	/// Brings a top-level dialog to the front.
	pub fn activate(&self) {
		unsafe {
			let _ = SetForegroundWindow(self.raw());
		}
	}
}

fn set_window_text(window: HWND, text: &str) {
	let text = wide(text);
	unsafe {
		let _ = SetWindowTextW(window, PCWSTR(text.as_ptr()));
	}
}

fn window_text(window: HWND) -> String {
	let length = unsafe { GetWindowTextLengthW(window) };
	let mut buffer = vec![0u16; usize::try_from(length).unwrap_or(0) + 1];
	let copied = unsafe {
		GetWindowTextW(
			window,
			PWSTR(buffer.as_mut_ptr()),
			i32::try_from(buffer.len()).unwrap_or(i32::MAX),
		)
	};
	String::from_utf16_lossy(&buffer[..usize::try_from(copied).unwrap_or(0)])
}

/// Reads a text that a control copies without saying how long it is. `copy` fills the buffer
/// it is given and answers how many characters it copied; the buffer grows until the text fits
/// with room to spare.
fn read_growing(mut copy: impl FnMut(&mut [u16]) -> usize) -> String {
	let mut buffer = vec![0u16; 256];
	loop {
		let copied = copy(&mut buffer).min(buffer.len());
		if copied + 1 < buffer.len() {
			return String::from_utf16_lossy(&buffer[..copied]);
		}
		buffer.resize(buffer.len() * 2, 0);
	}
}

/// Asks a dialog, from any thread, to call [`DialogHandler::refresh`] on its own thread.
#[derive(Clone, Debug)]
pub struct RefreshPoster(isize);

impl RefreshPoster {
	/// Posting after the dialog is gone does nothing.
	pub fn post(&self) {
		unsafe {
			let _ = PostMessageW(Some(HWND(self.0 as _)), WM_REFRESH, WPARAM(0), LPARAM(0));
		}
	}
}

pub const fn refresh_poster(dialog: &Dialog) -> RefreshPoster {
	RefreshPoster(dialog.0)
}

/// Where a dialog keeps its handler, behind `DWLP_USER`.
struct Slot {
	/// Taken out while a call runs, so a message that arrives during the call is ignored (a
	/// refresh is remembered instead).
	handler: Cell<Option<Box<dyn DialogHandler>>>,
	busy: Cell<bool>,
	/// The window is gone. A running call drops the handler and the slot when it returns.
	destroyed: Cell<bool>,
	/// A refresh arrived while a call ran, for example while `ShellExecuteW` pumped messages;
	/// it runs once that call returns, so the dialog never stays out of date.
	refresh_pending: Cell<bool>,
}

thread_local! {
	/// The slot the last `WM_INITDIALOG` on this thread took over, so a failed creation knows
	/// whether it still owns its slot.
	static CLAIMED: Cell<usize> = const { Cell::new(0) };
}

fn slot_of(window: HWND) -> *mut Slot {
	unsafe { GetWindowLongPtrW(window, DWLP_USER) as *mut Slot }
}

/// Calls the handler, unless it is busy with another message or the dialog has none.
pub(crate) fn call<R>(
	window: HWND,
	f: impl FnOnce(&mut dyn DialogHandler, &Dialog) -> R,
) -> Option<R> {
	let slot = slot_of(window);
	if slot.is_null() {
		return None;
	}
	let mut handler = unsafe { &*slot }.handler.take()?;
	unsafe { &*slot }.busy.set(true);
	let result = catch_unwind(AssertUnwindSafe(|| f(&mut *handler, &Dialog(window.0 as isize))));
	unsafe { &*slot }.busy.set(false);
	if unsafe { &*slot }.destroyed.get() {
		drop(handler);
		drop(unsafe { Box::from_raw(slot) });
	} else {
		unsafe { &*slot }.handler.set(Some(handler));
		if unsafe { &*slot }.refresh_pending.take() {
			call(window, DialogHandler::refresh);
		}
	}
	result.map_err(|_| tracing::error!("a dialog handler panicked")).ok()
}

unsafe extern "system" fn dialog_proc(
	window: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> isize {
	catch_unwind(AssertUnwindSafe(|| handle(window, message, wparam, lparam))).unwrap_or_else(
		|_| {
			tracing::error!("a dialog procedure panicked");
			0
		},
	)
}

fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
	match message {
		INIT => {
			CLAIMED.set(lparam.0.cast_unsigned());
			unsafe { SetWindowLongPtrW(window, DWLP_USER, lparam.0) };
			if let Some(Some(id)) = call(window, DialogHandler::init) {
				let control = Dialog(window.0 as isize).control(id);
				unsafe {
					SendMessageW(
						window,
						WM_NEXTDLGCTL as u32,
						WPARAM(control.0 as usize),
						LPARAM(1),
					)
				};
			}
			// FALSE: focus moves only when `init` asked for it.
			0
		}
		COMMAND => {
			#[allow(clippy::cast_possible_truncation, reason = "LOWORD and HIWORD")]
			let (id, notification) = (wparam.0 as u16, (wparam.0 >> 16) as u16);
			call(window, |handler, dialog| handler.command(dialog, id, notification));
			1
		}
		NOTIFY => {
			// lParam points at the header every notification starts with: who sent it, and what.
			let header = unsafe { (lparam.0 as *const NMHDR).as_ref() };
			if let Some(header) = header
				&& let Ok(id) = u16::try_from(header.idFrom)
			{
				let code = header.code.cast_signed();
				call(window, |handler, dialog| handler.notify(dialog, id, code));
			}
			// 0 leaves each notification's outcome to the control, such as letting a row change.
			0
		}
		WM_REFRESH => {
			let slot = slot_of(window);
			if !slot.is_null() && unsafe { &*slot }.busy.get() {
				unsafe { &*slot }.refresh_pending.set(true);
			} else {
				call(window, DialogHandler::refresh);
			}
			1
		}
		NC_DESTROY => {
			let slot = slot_of(window);
			if !slot.is_null() {
				unsafe { SetWindowLongPtrW(window, DWLP_USER, 0) };
				unsafe { &*slot }.destroyed.set(true);
				if !unsafe { &*slot }.busy.get() {
					drop(unsafe { Box::from_raw(slot) });
				}
			}
			0
		}
		_ => 0,
	}
}

/// Runs `create`, which may claim a slot through `WM_INITDIALOG`, and returns what it claimed. A
/// dialog that a handler's init creates meanwhile claims its own slot without touching this one.
fn claiming<R>(create: impl FnOnce() -> R) -> (R, usize) {
	let outer = CLAIMED.replace(0);
	let result = create();
	(result, CLAIMED.replace(outer))
}

/// Registers the common controls' list view class, once per process, as their documentation
/// asks before a list view is created. Current Windows would also register it on demand, when
/// the dialog asks for the class, with or without a manifest.
fn register_list_view() {
	static REGISTERED: Once = Once::new();
	REGISTERED.call_once(|| {
		#[allow(clippy::cast_possible_truncation, reason = "the structure is 8 bytes")]
		let controls = INITCOMMONCONTROLSEX {
			dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
			dwICC: ICC_LISTVIEW_CLASSES as u32,
		};
		unsafe {
			let _ = InitCommonControlsEx(&raw const controls);
		}
	});
}

fn create(
	parent: isize,
	template: &DialogTemplate,
	handler: Box<dyn DialogHandler>,
) -> Result<Dialog> {
	if template.items.iter().any(|item| item.class == ControlClass::ListView) {
		register_list_view();
	}
	let words = template.to_bytes();
	// Windows reads templates from DWORD-aligned memory.
	let mut aligned = vec![0u32; words.len().div_ceil(2)];
	unsafe {
		std::ptr::copy_nonoverlapping(words.as_ptr(), aligned.as_mut_ptr().cast(), words.len());
	}
	let slot = Box::into_raw(Box::new(Slot {
		handler: Cell::new(Some(handler)),
		busy: Cell::new(false),
		destroyed: Cell::new(false),
		refresh_pending: Cell::new(false),
	}));
	let parent = (parent != 0).then_some(HWND(parent as _));
	let (window, claimed) = claiming(|| unsafe {
		CreateDialogIndirectParamW(
			None,
			aligned.as_ptr().cast(),
			parent,
			Some(dialog_proc),
			LPARAM(slot as isize),
		)
	});
	if window.0.is_null() {
		let error = std::io::Error::last_os_error();
		if claimed != slot as usize {
			drop(unsafe { Box::from_raw(slot) });
		}
		return Err(Error { message: format!("can't create a dialog: {error}") });
	}
	Ok(Dialog(window.0 as isize))
}

/// A dialog inside `parent`, such as a preferences page. Its template carries `WS_CHILD`.
pub fn create_child_dialog(
	parent: isize,
	template: &DialogTemplate,
	handler: Box<dyn DialogHandler>,
) -> Result<Dialog> {
	create(parent, template, handler)
}

/// A top-level dialog owned by `owner`, hidden until [`Dialog::show`]. Its template carries
/// `WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME`. Tab and access keys only work once
/// the message loop of the thread that made it passes the dialog's messages to `IsDialogMessage`.
pub fn create_modeless_dialog(
	owner: isize,
	template: &DialogTemplate,
	handler: Box<dyn DialogHandler>,
) -> Result<Dialog> {
	create(owner, template, handler)
}

/// Destroys the dialog; its handler is dropped once no call to it is running.
pub fn destroy(dialog: Dialog) {
	unsafe {
		let _ = DestroyWindow(dialog.raw());
	}
}

#[cfg(test)]
mod tests {
	use std::any::Any;
	use std::cell::RefCell;
	use std::fmt;
	use std::rc::Rc;
	use std::sync::{Arc, Mutex};

	use tracing::field::Field;
	use tracing::{Event, Level, Subscriber};
	use tracing_subscriber::layer::{Context, Layer, SubscriberExt as _};

	use super::{Dialog, DialogHandler, create_child_dialog, create_modeless_dialog, destroy};
	use crate::bindings::Windows::Win32::{
		BN_CLICKED, BS_AUTOCHECKBOX, CB_SETEDITSEL, CBS_AUTOHSCROLL, CBS_DROPDOWN,
		CBS_DROPDOWNLIST, DS_CONTROL, DS_MODALFRAME, ES_MULTILINE, ES_READONLY, GetClientRect,
		GetSystemMetrics, GetWindowTextW, HWND, LBS_NOTIFY, LPARAM, LVIS_SELECTED,
		LVM_GETCOLUMNWIDTH, LVM_GETCOUNTPERPAGE, LVM_GETTOPINDEX, RECT, SM_CXVSCROLL, SendMessageW,
		WM_CLOSE, WM_COMMAND, WPARAM, WS_BORDER, WS_CAPTION, WS_CHILD, WS_POPUP, WS_SYSMENU,
		WS_TABSTOP, WS_VSCROLL,
	};
	use crate::template::{ControlClass, DialogItem, DialogTemplate, shell_font};
	use crate::testing::{
		hidden_window, pump_messages, send_notify, text_selection, wants_all_keys,
	};
	use crate::{notify, style};

	#[test]
	fn a_dialog_created_during_another_ones_creation_keeps_its_own_claim() {
		let ((), outer) = super::claiming(|| {
			// The outer dialog's WM_INITDIALOG claims its slot, then its init creates another.
			super::CLAIMED.set(1);
			let ((), inner) = super::claiming(|| super::CLAIMED.set(2));
			assert_eq!(inner, 2);
		});
		assert_eq!(outer, 1);
	}

	fn item(id: u16, class: ControlClass, text: &str, style: i32) -> DialogItem {
		DialogItem {
			id,
			class,
			text: text.to_owned(),
			style: style.cast_unsigned(),
			x: 7,
			y: 7 + 16 * i16::try_from(id % 10).unwrap(),
			cx: 80,
			cy: 14,
		}
	}

	const MODELESS: u32 = WS_POPUP | (WS_CAPTION | WS_SYSMENU | DS_MODALFRAME) as u32;

	fn template(style: u32) -> DialogTemplate {
		DialogTemplate {
			style,
			title: "Log in to Spotify".to_owned(),
			cx: 200,
			cy: 140,
			font: shell_font(),
			items: vec![
				item(101, ControlClass::Static, "Not logged in to Spotify.", 0),
				item(102, ControlClass::Button, "&Log in", WS_TABSTOP),
				item(103, ControlClass::Static, "Co&de and page:", 0),
				item(104, ControlClass::Edit, "", WS_TABSTOP | ES_READONLY),
				item(107, ControlClass::ComboBox, "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST),
				item(2, ControlClass::Button, "Close", WS_TABSTOP),
			],
		}
	}

	fn child_template() -> DialogTemplate {
		DialogTemplate { title: String::new(), ..template((WS_CHILD | DS_CONTROL) as u32) }
	}

	#[derive(Default)]
	pub struct Record {
		pub inits: usize,
		pub commands: Vec<(u16, u16)>,
		pub notifications: Vec<(u16, i32)>,
		pub refreshes: usize,
		pub dropped: bool,
	}

	#[derive(Default)]
	struct Recorder {
		record: Rc<RefCell<Record>>,
		focus: Option<u16>,
		panic_on_command: bool,
		destroy_on_command: bool,
		/// Posts a refresh and pumps messages inside `command`, as `ShellExecuteW` can.
		pump_on_command: bool,
	}

	impl DialogHandler for Recorder {
		fn init(&mut self, _dialog: &Dialog) -> Option<u16> {
			self.record.borrow_mut().inits += 1;
			self.focus
		}

		fn command(&mut self, dialog: &Dialog, id: u16, notification: u16) {
			assert!(!self.panic_on_command, "a handler bug");
			self.record.borrow_mut().commands.push((id, notification));
			if self.pump_on_command {
				super::refresh_poster(dialog).post();
				pump_messages();
			}
			if self.destroy_on_command {
				destroy(*dialog);
				// Still running after the window is gone: the handler must still be alive.
				self.record.borrow_mut().commands.push((0, 0));
			}
		}

		fn refresh(&mut self, _dialog: &Dialog) {
			self.record.borrow_mut().refreshes += 1;
		}

		fn notify(&mut self, _dialog: &Dialog, id: u16, code: i32) {
			self.record.borrow_mut().notifications.push((id, code));
		}
	}

	impl Drop for Recorder {
		fn drop(&mut self) {
			self.record.borrow_mut().dropped = true;
		}
	}

	fn child(recorder: Recorder) -> (Dialog, Rc<RefCell<Record>>) {
		let record = Rc::clone(&recorder.record);
		let dialog =
			create_child_dialog(hidden_window(), &child_template(), Box::new(recorder)).unwrap();
		(dialog, record)
	}

	fn click(dialog: Dialog, id: u16) {
		let wparam = usize::from(id) | (usize::try_from(BN_CLICKED).unwrap() << 16);
		unsafe {
			SendMessageW(HWND(dialog.hwnd() as _), WM_COMMAND as u32, WPARAM(wparam), LPARAM(0))
		};
	}

	#[test]
	fn child_dialog_creates_its_controls_and_calls_init() {
		let (dialog, record) = child(Recorder::default());
		assert_eq!(dialog.text(102), "&Log in");
		assert_eq!(dialog.text(101), "Not logged in to Spotify.");
		assert_eq!(record.borrow().inits, 1);
		destroy(dialog);
	}

	#[test]
	fn modeless_dialog_has_its_caption_and_focuses_what_init_asks() {
		let mut recorder = Recorder::default();
		recorder.focus = Some(104);
		let dialog =
			create_modeless_dialog(hidden_window(), &template(MODELESS), Box::new(recorder))
				.unwrap();
		let mut caption = [0u16; 64];
		let length = unsafe {
			GetWindowTextW(HWND(dialog.hwnd() as _), windows_core::PWSTR(caption.as_mut_ptr()), 64)
		};
		assert_eq!(
			String::from_utf16_lossy(&caption[..usize::try_from(length).unwrap()]),
			"Log in to Spotify"
		);
		assert_eq!(dialog.focused(), Some(104));
		destroy(dialog);
	}

	#[test]
	fn a_dialog_title_can_be_set_and_read_back() {
		let dialog = create_modeless_dialog(
			hidden_window(),
			&template(MODELESS),
			Box::new(Recorder::default()),
		)
		.unwrap();
		dialog.set_title("Copy a Spotify artist's link");
		assert_eq!(dialog.title(), "Copy a Spotify artist's link");
		destroy(dialog);
	}

	#[test]
	fn commands_reach_the_handler() {
		let (dialog, record) = child(Recorder::default());
		click(dialog, 102);
		assert_eq!(record.borrow().commands, [(102, u16::try_from(BN_CLICKED).unwrap())]);
		destroy(dialog);
	}

	#[test]
	fn escape_reaches_the_handler_as_idcancel() {
		let recorder = Recorder::default();
		let record = Rc::clone(&recorder.record);
		let dialog =
			create_modeless_dialog(hidden_window(), &template(MODELESS), Box::new(recorder))
				.unwrap();
		unsafe { SendMessageW(HWND(dialog.hwnd() as _), WM_CLOSE as u32, WPARAM(0), LPARAM(0)) };
		pump_messages();
		assert!(
			record.borrow().commands.iter().any(|&(id, _)| id == 2),
			"{:?}",
			record.borrow().commands
		);
		destroy(dialog);
	}

	#[test]
	fn set_text_enable_and_combo_round_trip() {
		let (dialog, _record) = child(Recorder::default());
		dialog.set_text(104, "Code: KKGT-2024\r\nPage: https://spotify.com/pair");
		assert_eq!(dialog.text(104), "Code: KKGT-2024\r\nPage: https://spotify.com/pair");
		dialog.enable(102, false);
		assert!(!dialog.is_enabled(102));
		dialog.enable(102, true);
		assert!(dialog.is_enabled(102));
		assert_eq!(dialog.combo_selection(107), None);
		for text in ["96 kbit/s", "160 kbit/s", "320 kbit/s"] {
			dialog.combo_add(107, text);
		}
		dialog.combo_select(107, 2);
		assert_eq!(dialog.combo_selection(107), Some(2));
		destroy(dialog);
	}

	#[test]
	fn a_list_box_holds_and_selects_its_items() {
		let template = DialogTemplate {
			items: vec![item(
				109,
				ControlClass::ListBox,
				"",
				WS_TABSTOP | WS_VSCROLL | WS_BORDER | LBS_NOTIFY,
			)],
			..template(MODELESS)
		};
		let dialog =
			create_modeless_dialog(hidden_window(), &template, Box::new(Recorder::default()))
				.unwrap();
		for text in ["Liked Songs", "Church / Sunday set", "Getty favourites"] {
			dialog.list_add(109, text);
		}
		assert_eq!(dialog.list_count(109), 3);
		assert_eq!(dialog.list_text(109, 1), "Church / Sunday set");
		assert_eq!(
			dialog.list_texts(109),
			["Liked Songs", "Church / Sunday set", "Getty favourites"]
		);
		assert_eq!(dialog.list_selection(109), None);
		dialog.list_select(109, 1);
		assert_eq!(dialog.list_selection(109), Some(1));
		dialog.list_clear(109);
		assert_eq!(dialog.list_count(109), 0);
		assert!(dialog.list_texts(109).is_empty());
		assert_eq!(dialog.list_selection(109), None);
		destroy(dialog);
	}

	const LIST: u16 = 111;

	fn check_list() -> DialogItem {
		DialogItem { style: style::CHECK_LIST, cy: 60, ..item(LIST, ControlClass::ListView, "", 0) }
	}

	fn dialog_with(items: Vec<DialogItem>) -> Dialog {
		let template = DialogTemplate { items, ..template(MODELESS) };
		create_modeless_dialog(hidden_window(), &template, Box::new(Recorder::default())).unwrap()
	}

	#[test]
	fn a_check_list_holds_rows_and_their_ticks() {
		let dialog = dialog_with(vec![check_list()]);
		dialog.check_list_init(LIST);
		dialog.check_list_add(LIST, "Liked Songs", true);
		dialog.check_list_add(LIST, "Church / Sunday set", false);
		assert_eq!(dialog.check_list_count(LIST), 2);
		assert_eq!(dialog.check_list_text(LIST, 1), "Church / Sunday set");
		assert_eq!(dialog.check_list_texts(LIST), ["Liked Songs", "Church / Sunday set"]);
		assert!(dialog.is_row_checked(LIST, 0));
		assert!(!dialog.is_row_checked(LIST, 1));
		dialog.set_row_checked(LIST, 1, true);
		dialog.set_row_checked(LIST, 0, false);
		assert!(!dialog.is_row_checked(LIST, 0) && dialog.is_row_checked(LIST, 1));
		assert_eq!(dialog.check_list_selection(LIST), None);
		dialog.check_list_select(LIST, 1);
		assert_eq!(dialog.check_list_selection(LIST), Some(1));
		dialog.check_list_clear(LIST);
		assert_eq!(dialog.check_list_count(LIST), 0);
		assert_eq!(dialog.check_list_selection(LIST), None);
		destroy(dialog);
	}

	#[test]
	fn a_list_view_is_a_check_list_once_it_is_set_up() {
		let dialog = dialog_with(vec![check_list()]);
		assert!(!dialog.is_check_list(LIST));
		dialog.check_list_init(LIST);
		assert!(dialog.is_check_list(LIST));
		destroy(dialog);
	}

	#[test]
	fn selecting_a_row_scrolls_it_into_view() {
		let dialog = dialog_with(vec![check_list()]);
		dialog.check_list_init(LIST);
		for row in 0..30 {
			dialog.check_list_add(LIST, &format!("Playlist {row}"), false);
		}
		let send = |message| dialog.send(LIST, message, 0, 0);
		let page = send(LVM_GETCOUNTPERPAGE);
		assert!(0 < page && page < 29, "{page} rows fit");
		assert_eq!(send(LVM_GETTOPINDEX), 0);
		dialog.check_list_select(LIST, 29);
		let top = send(LVM_GETTOPINDEX);
		assert!(top <= 29 && 29 < top + page, "row 29 is out of view: {top}..{}", top + page);
		destroy(dialog);
	}

	#[test]
	fn a_check_list_reads_rows_of_any_length() {
		let dialog = dialog_with(vec![check_list()]);
		dialog.check_list_init(LIST);
		let long = "In Christ Alone ".repeat(40);
		dialog.check_list_add(LIST, &long, false);
		assert_eq!(dialog.check_list_text(LIST, 0), long);
		assert_eq!(dialog.check_list_text(LIST, 1), "", "there is no second row");
		destroy(dialog);
	}

	#[test]
	fn a_check_list_column_leaves_room_for_the_scroll_bar() {
		let dialog = dialog_with(vec![check_list()]);
		dialog.check_list_init(LIST);
		let mut client = RECT::default();
		assert!(unsafe { GetClientRect(dialog.control(LIST), &raw mut client) }.as_bool());
		let scroll_bar = unsafe { GetSystemMetrics(SM_CXVSCROLL) };
		let width = dialog.send(LIST, LVM_GETCOLUMNWIDTH, 0, 0);
		assert!(client.right > scroll_bar && scroll_bar > 0);
		assert_eq!(width, isize::try_from(client.right - scroll_bar).unwrap());
		destroy(dialog);
	}

	#[test]
	fn a_check_list_follows_its_label_in_tab_order() {
		let mut items = template(MODELESS).items;
		items.splice(2..2, [item(110, ControlClass::Static, "&Playlists:", 0), check_list()]);
		let dialog = dialog_with(items);
		assert_eq!(dialog.tab_order(), [102, LIST, 104, 107, 2]);
		destroy(dialog);
	}

	const SEARCH: u16 = 112;

	fn report_list() -> DialogItem {
		DialogItem {
			style: style::REPORT_LIST,
			cx: 180,
			cy: 60,
			..item(LIST, ControlClass::ListView, "", 0)
		}
	}

	/// A combo box whose text can be typed in, with a drop-down list of earlier texts.
	fn search_field() -> DialogItem {
		let style = CBS_DROPDOWN | CBS_AUTOHSCROLL | WS_VSCROLL | WS_TABSTOP;
		DialogItem { cy: 60, ..item(SEARCH, ControlClass::ComboBox, "", style) }
	}

	#[test]
	fn a_report_list_holds_rows_in_columns_and_several_selected() {
		let dialog = dialog_with(vec![report_list()]);
		dialog.report_init(LIST, &[("#", 8), ("Title", 40), ("Artist", 52)]);
		assert_eq!(dialog.report_columns(LIST), ["#", "Title", "Artist"]);
		dialog.report_add(LIST, &["1", "In Christ Alone", "Keith Getty, Kristyn Getty"]);
		dialog.report_add(LIST, &["2", "The Power of the Cross", "Keith Getty, Kristyn Getty"]);
		assert_eq!(dialog.report_count(LIST), 2);
		assert_eq!(
			dialog.report_row(LIST, 1),
			["2", "The Power of the Cross", "Keith Getty, Kristyn Getty"]
		);
		assert!(dialog.report_selected(LIST).is_empty());
		dialog.report_select_only(LIST, 1);
		assert_eq!(dialog.report_selected(LIST), [1]);
		// Control+click adds row 0 to the selection.
		let selected = LVIS_SELECTED.cast_unsigned();
		dialog.set_row_state(LIST, 0, selected, selected);
		assert_eq!(dialog.report_selected(LIST), [0, 1]);
		dialog.report_select_only(LIST, 0);
		assert_eq!(dialog.report_selected(LIST), [0]);
		dialog.report_clear(LIST);
		assert_eq!(dialog.report_count(LIST), 0);
		assert!(dialog.report_selected(LIST).is_empty());
		destroy(dialog);
	}

	#[test]
	fn a_report_lists_columns_share_its_width_less_the_scroll_bar() {
		let dialog = dialog_with(vec![report_list()]);
		dialog.report_init(LIST, &[("#", 8), ("Title", 40), ("Artist", 52)]);
		let mut client = RECT::default();
		assert!(unsafe { GetClientRect(dialog.control(LIST), &raw mut client) }.as_bool());
		let room =
			isize::try_from(client.right - unsafe { GetSystemMetrics(SM_CXVSCROLL) }).unwrap();
		assert!(room > 100, "{room}");
		let widths: Vec<isize> =
			(0..3).map(|column| dialog.send(LIST, LVM_GETCOLUMNWIDTH, column, 0)).collect();
		assert_eq!(widths, [room * 8 / 100, room * 40 / 100, room * 52 / 100]);
		destroy(dialog);
	}

	#[test]
	fn a_report_list_reads_cells_of_any_length() {
		let dialog = dialog_with(vec![report_list()]);
		let long = "In Christ Alone ".repeat(40);
		dialog.report_init(LIST, &[(&long, 50), ("Artist", 50)]);
		dialog.report_add(LIST, &["1", &long]);
		assert_eq!(dialog.report_columns(LIST), [long.as_str(), "Artist"]);
		assert_eq!(dialog.report_row(LIST, 0), ["1", long.as_str()]);
		destroy(dialog);
	}

	#[test]
	fn a_check_list_in_a_dialog_that_is_gone_has_no_selection() {
		let dialog = dialog_with(vec![check_list()]);
		dialog.check_list_init(LIST);
		dialog.check_list_add(LIST, "Liked Songs", false);
		dialog.check_list_select(LIST, 0);
		destroy(dialog);
		assert_eq!(dialog.check_list_selection(LIST), None);
	}

	#[test]
	fn a_report_list_in_a_dialog_that_is_gone_has_no_selected_rows() {
		let dialog = dialog_with(vec![report_list()]);
		dialog.report_init(LIST, &[("Title", 100)]);
		dialog.report_add(LIST, &["In Christ Alone"]);
		dialog.report_select_only(LIST, 0);
		destroy(dialog);
		assert!(dialog.report_selected(LIST).is_empty());
	}

	#[test]
	fn a_control_that_isnt_a_list_view_has_no_selected_rows() {
		let dialog = dialog_with(vec![search_field()]);
		dialog.combo_add(SEARCH, "in christ alone");
		assert!(dialog.report_selected(999).is_empty(), "there is no control 999");
		assert!(dialog.report_selected(SEARCH).is_empty(), "a combo box has no rows");
		destroy(dialog);
	}

	#[test]
	fn an_editable_combo_box_keeps_its_items_and_its_own_text() {
		let dialog = dialog_with(vec![search_field()]);
		assert!(dialog.combo_texts(SEARCH).is_empty());
		dialog.combo_add(SEARCH, "in christ alone");
		dialog.combo_add(SEARCH, "bach cantatas");
		assert_eq!(dialog.combo_texts(SEARCH), ["in christ alone", "bach cantatas"]);
		dialog.set_text(SEARCH, "getty");
		assert_eq!(dialog.text(SEARCH), "getty");
		dialog.combo_clear(SEARCH);
		assert!(dialog.combo_texts(SEARCH).is_empty());
		assert_eq!(dialog.text(SEARCH), "", "clearing the list empties the text too");
		destroy(dialog);
	}

	#[test]
	fn selecting_all_text_selects_all_of_an_editable_combo_boxs_text() {
		let dialog = dialog_with(vec![search_field()]);
		dialog.set_text(SEARCH, "getty");
		// Start from a caret after the first letter.
		dialog.send(SEARCH, CB_SETEDITSEL, 0, 1 | (1 << 16));
		assert_eq!(text_selection(&dialog, SEARCH), (1, 1));
		dialog.select_all_text(SEARCH);
		assert_eq!(text_selection(&dialog, SEARCH), (0, 5));
		destroy(dialog);
	}

	#[test]
	fn focus_in_a_combo_boxs_edit_counts_as_focus_within_it() {
		let dialog = dialog_with(vec![search_field(), report_list()]);
		dialog.focus(SEARCH);
		assert!(dialog.has_focus_within(SEARCH));
		assert!(!dialog.has_focus_within(LIST));
		assert_ne!(dialog.focused(), Some(SEARCH));
		dialog.focus(LIST);
		assert!(dialog.has_focus_within(LIST));
		assert!(!dialog.has_focus_within(SEARCH));
		destroy(dialog);
	}

	#[test]
	fn a_double_click_in_a_list_view_reaches_the_handler() {
		let recorder = Recorder::default();
		let record = Rc::clone(&recorder.record);
		let template = DialogTemplate { items: vec![report_list()], ..template(MODELESS) };
		let dialog =
			create_modeless_dialog(hidden_window(), &template, Box::new(recorder)).unwrap();
		send_notify(&dialog, LIST, notify::NM_DBLCLK);
		assert_eq!(record.borrow().notifications, [(LIST, notify::NM_DBLCLK)]);
		destroy(dialog);
	}

	#[test]
	fn checkboxes_can_be_checked_and_unchecked() {
		let template = DialogTemplate {
			items: vec![item(
				108,
				ControlClass::Button,
				"Artist links add the &whole discography",
				WS_TABSTOP | BS_AUTOCHECKBOX,
			)],
			..child_template()
		};
		let dialog =
			create_child_dialog(hidden_window(), &template, Box::new(Recorder::default())).unwrap();
		assert!(!dialog.is_checked(108));
		dialog.set_checked(108, true);
		assert!(dialog.is_checked(108));
		dialog.set_checked(108, false);
		assert!(!dialog.is_checked(108));
		destroy(dialog);
	}

	#[test]
	fn tab_order_follows_creation_order() {
		let (dialog, _record) = child(Recorder::default());
		assert_eq!(dialog.tab_order(), [102, 104, 107, 2]);
		dialog.enable(104, false);
		assert_eq!(dialog.tab_order(), [102, 107, 2]);
		destroy(dialog);
	}

	#[test]
	fn hidden_controls_leave_the_tab_order_until_shown_again() {
		let (dialog, _record) = child(Recorder::default());
		assert!(dialog.is_visible(104));
		dialog.set_visible(104, false);
		assert!(!dialog.is_visible(104));
		assert_eq!(dialog.tab_order(), [102, 107, 2]);
		dialog.set_visible(104, true);
		assert!(dialog.is_visible(104));
		assert_eq!(dialog.tab_order(), [102, 104, 107, 2]);
		destroy(dialog);
	}

	#[test]
	fn only_multiline_edits_keep_escape_and_enter_from_the_dialog() {
		let mut with_multiline = child_template();
		with_multiline.items.push(item(
			105,
			ControlClass::Edit,
			"",
			WS_TABSTOP | ES_READONLY | ES_MULTILINE,
		));
		let dialog =
			create_child_dialog(hidden_window(), &with_multiline, Box::new(Recorder::default()))
				.unwrap();
		assert!(!wants_all_keys(&dialog, 102));
		assert!(!wants_all_keys(&dialog, 104));
		assert!(wants_all_keys(&dialog, 105));
		destroy(dialog);
	}

	#[test]
	fn refresh_poster_reaches_the_handler_and_is_harmless_after_destroy() {
		let (dialog, record) = child(Recorder::default());
		let poster = super::refresh_poster(&dialog);
		let from_another_thread = poster.clone();
		std::thread::spawn(move || from_another_thread.post()).join().unwrap();
		pump_messages();
		assert_eq!(record.borrow().refreshes, 1);
		destroy(dialog);
		poster.post();
		pump_messages();
		assert_eq!(record.borrow().refreshes, 1);
	}

	#[test]
	fn focus_moves_to_the_named_control() {
		let (dialog, _record) = child(Recorder::default());
		dialog.focus(104);
		assert_eq!(dialog.focused(), Some(104));
		dialog.focus(102);
		assert_eq!(dialog.focused(), Some(102));
		assert_eq!(Dialog::from_hwnd(dialog.hwnd()), dialog);
		destroy(dialog);
	}

	#[test]
	fn refresh_that_arrives_during_a_call_runs_after_it() {
		let mut recorder = Recorder::default();
		recorder.pump_on_command = true;
		let (dialog, record) = child(recorder);
		click(dialog, 102);
		assert_eq!(record.borrow().refreshes, 1, "the refresh was dropped");
		pump_messages();
		assert_eq!(record.borrow().refreshes, 1);
		destroy(dialog);
	}

	#[test]
	fn a_test_reaches_the_handler_as_its_own_type_until_the_dialog_is_gone() {
		let (dialog, _record) = child(Recorder::default());
		let found = crate::testing::with_handler(&dialog, |handler, seen| {
			let handler: &dyn Any = handler;
			(handler.is::<Recorder>(), *seen)
		});
		assert_eq!(found, Some((true, dialog)));
		destroy(dialog);
		assert_eq!(crate::testing::with_handler(&dialog, |_, _| ()), None);
	}

	#[test]
	fn destroy_drops_the_handler() {
		let (dialog, record) = child(Recorder::default());
		assert!(dialog.is_alive());
		destroy(dialog);
		assert!(record.borrow().dropped);
		assert!(!dialog.is_alive());
	}

	#[test]
	fn handler_that_destroys_its_dialog_is_dropped_after_its_call() {
		let mut recorder = Recorder::default();
		recorder.destroy_on_command = true;
		let (dialog, record) = child(recorder);
		click(dialog, 102);
		assert_eq!(record.borrow().commands, [(102, u16::try_from(BN_CLICKED).unwrap()), (0, 0)]);
		assert!(record.borrow().dropped);
		assert!(!dialog.is_alive());
	}

	#[test]
	fn panicking_handler_does_not_unwind_into_user32() {
		let mut recorder = Recorder::default();
		recorder.panic_on_command = true;
		let (dialog, record) = child(recorder);
		click(dialog, 102);
		click(dialog, 102);
		assert!(record.borrow().commands.is_empty());
		assert!(dialog.is_alive());
		destroy(dialog);
		assert!(record.borrow().dropped);
	}

	/// Records the level and message of every event.
	#[derive(Clone, Default)]
	struct Events(Arc<Mutex<Vec<(Level, String)>>>);

	impl<S: Subscriber> Layer<S> for Events {
		fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
			let mut message = String::new();
			event.record(&mut |field: &Field, value: &dyn fmt::Debug| {
				if field.name() == "message" {
					message = format!("{value:?}");
				}
			});
			self.0.lock().unwrap().push((*event.metadata().level(), message));
		}
	}

	#[test]
	fn a_panicking_handler_is_reported_through_tracing() {
		let mut recorder = Recorder::default();
		recorder.panic_on_command = true;
		let (dialog, _record) = child(recorder);
		let events = Events::default();
		let subscriber = tracing_subscriber::registry().with(events.clone());
		tracing::subscriber::with_default(subscriber, || click(dialog, 102));
		assert_eq!(
			*events.0.lock().unwrap(),
			[(Level::ERROR, "a dialog handler panicked".to_owned())]
		);
		assert!(dialog.is_alive());
		destroy(dialog);
	}
}
