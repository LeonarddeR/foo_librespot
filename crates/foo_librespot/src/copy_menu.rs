//! Right-click > Spotify: copies the web links of the selected Spotify tracks or episodes, or of
//! the album, an artist or the show of the one Spotify track or episode selected.
//!
//! "Copy track link" and "Copy episode link" show whenever the selection holds an item of their
//! kind, read from the paths alone, and copy each such item once, in order. The other three follow
//! the open commands' rules ([`crate::spotify_menu`]). A bound key runs a command whatever the
//! menu would show; when nothing in the selection fits, a popup says what to select.

use std::collections::HashSet;
use std::ops::ControlFlow;

use foo_librespot_core::link::parse_item;
use foo_librespot_core::related::Related;
use foxide2k::contextmenu::{ContextMenuCommand, ContextMenuGroup, Shown};
use foxide2k::error::Result;
use foxide2k::guid::Guid;
use foxide2k::metadb::HandleList;
use foxide2k::popup::PopupIcon;

use crate::clipboard::copy_links;
use crate::errors::show_message;
use crate::related::Action;
use crate::spotify_menu::{
	Kind, Source, SpotifyGroup, SpotifyItem, open, open_artists, shown_for, spotify_items, title_of,
};

/// Copies the web links of the selected tracks.
pub struct CopyTrackLink;

impl ContextMenuCommand for CopyTrackLink {
	const GUID: Guid = Guid::from_u128(0x0a74113a_1510_4392_b2f2_3aeec5d8f077);
	const NAME: &'static str = "Copy track link";
	const DESCRIPTION: &'static str = "Copies the web links of the selected Spotify tracks.";
	const PARENT: Guid = SpotifyGroup::GUID;
	const SORT_PRIORITY: f64 = 4.0;

	fn shown(selection: &HandleList<'_>) -> Shown {
		shown_for_any(selection, Kind::Track)
	}

	fn execute(selection: &HandleList<'_>) -> Result<()> {
		copy_items(spotify_items(selection), Kind::Track, Source::Selection, Self::NAME);
		Ok(())
	}
}

/// Copies the web link of the selected track's album.
pub struct CopyAlbumLink;

impl ContextMenuCommand for CopyAlbumLink {
	const GUID: Guid = Guid::from_u128(0xba7a2da9_4a9c_40f2_b1c5_d4582a98bb75);
	const NAME: &'static str = "Copy album link";
	const DESCRIPTION: &'static str = "Copies the web link of the selected Spotify track's album.";
	const PARENT: Guid = SpotifyGroup::GUID;
	const SORT_PRIORITY: f64 = 5.0;

	fn shown(selection: &HandleList<'_>) -> Shown {
		shown_for(selection, Kind::Track)
	}

	fn execute(selection: &HandleList<'_>) -> Result<()> {
		open(spotify_items(selection), Source::Selection, Self::NAME, Related::Album, Action::Copy);
		Ok(())
	}
}

/// Copies the web link of the selected track's artist when Spotify names one, or lists its
/// artists in the artist window to copy one.
pub struct CopyArtistLink;

impl ContextMenuCommand for CopyArtistLink {
	const GUID: Guid = Guid::from_u128(0x3c47af15_b7e2_4eac_b45c_5de880819385);
	const NAME: &'static str = "Copy artist link…";
	const DESCRIPTION: &'static str = "Copies the web link of the selected Spotify track's artist, or lists its artists to pick from.";
	const PARENT: Guid = SpotifyGroup::GUID;
	const SORT_PRIORITY: f64 = 6.0;

	fn shown(selection: &HandleList<'_>) -> Shown {
		shown_for(selection, Kind::Track)
	}

	fn execute(selection: &HandleList<'_>) -> Result<()> {
		open_artists(spotify_items(selection), Source::Selection, Self::NAME, Action::Copy);
		Ok(())
	}
}

/// Copies the web links of the selected episodes.
pub struct CopyEpisodeLink;

impl ContextMenuCommand for CopyEpisodeLink {
	const GUID: Guid = Guid::from_u128(0x6bd3a0cd_dc10_43b9_8a0a_08860184ee36);
	const NAME: &'static str = "Copy episode link";
	const DESCRIPTION: &'static str = "Copies the web links of the selected Spotify episodes.";
	const PARENT: Guid = SpotifyGroup::GUID;
	const SORT_PRIORITY: f64 = 7.0;

	fn shown(selection: &HandleList<'_>) -> Shown {
		shown_for_any(selection, Kind::Episode)
	}

	fn execute(selection: &HandleList<'_>) -> Result<()> {
		copy_items(spotify_items(selection), Kind::Episode, Source::Selection, Self::NAME);
		Ok(())
	}
}

/// Copies the web link of the selected episode's show.
pub struct CopyShowLink;

impl ContextMenuCommand for CopyShowLink {
	const GUID: Guid = Guid::from_u128(0xde87894a_d1a9_4cae_b05c_02c51609cddb);
	const NAME: &'static str = "Copy show link";
	const DESCRIPTION: &'static str = "Copies the web link of the selected Spotify episode's show.";
	const PARENT: Guid = SpotifyGroup::GUID;
	const SORT_PRIORITY: f64 = 8.0;

	fn shown(selection: &HandleList<'_>) -> Shown {
		shown_for(selection, Kind::Episode)
	}

	fn execute(selection: &HandleList<'_>) -> Result<()> {
		open(spotify_items(selection), Source::Selection, Self::NAME, Related::Show, Action::Copy);
		Ok(())
	}
}

/// Enabled once a path names a Spotify item of `kind`; hidden when none does or the selection
/// can't be read.
fn shown_for_any(selection: &HandleList<'_>, kind: Kind) -> Shown {
	let found = selection.try_for_each_path(|path| match parse_item(path) {
		Some(item) if Kind::of(item) == kind => ControlFlow::Break(()),
		_ => ControlFlow::Continue(()),
	});
	if matches!(found, Ok(ControlFlow::Break(()))) { Shown::Enabled } else { Shown::Hidden }
}

/// Copies the web links of the Spotify items of `kind` in `items`, taken from `source`, each once,
/// in order. One is named by its title, several by their count. When there are none, a popup
/// titled `command` says what `source` should hold.
pub fn copy_items(
	items: impl IntoIterator<Item = SpotifyItem>,
	kind: Kind,
	source: Source,
	command: &str,
) {
	let mut seen = HashSet::new();
	let picked: Vec<SpotifyItem> = items
		.into_iter()
		.filter(|(item, _)| Kind::of(*item) == kind && seen.insert(*item))
		.collect();
	let noun = noun_of(kind);
	let subject = match picked.as_slice() {
		[] => {
			show_message(command, source.wants_a(kind), PopupIcon::Information);
			return;
		}
		[(item, track)] => title_of(*item, track),
		several => format!("{} {noun}s", several.len()),
	};
	let links: Vec<String> = picked.iter().map(|(item, _)| item.web_url()).collect();
	copy_links(&links, noun, &subject);
}

/// What the console and a failure call an item of `kind`.
const fn noun_of(kind: Kind) -> &'static str {
	match kind {
		Kind::Track => "track",
		Kind::Episode => "episode",
	}
}

#[cfg(test)]
mod tests {
	use foo_librespot_core::SpotifyId;
	use foo_librespot_core::link::LinkKind;
	use foo_librespot_core::related::{Found, Opened, Related};
	use foxide2k::abi::contextmenu::{ENABLED_DEFAULT_ON, FLAG_DISABLED, FLAG_GRAYED};
	use foxide2k::contextmenu::ContextMenuGroup;
	use foxide2k::guid::Guid;
	use foxide2k::popup::PopupIcon;
	use foxide2k::testing::{FakeFields, FakeHandleList};
	use foxide2k_ui::host::destroy;
	use foxide2k_ui::notify::IDOK;
	use foxide2k_ui::testing::pump_messages;

	use super::{CopyAlbumLink, CopyArtistLink, CopyEpisodeLink, CopyShowLink, CopyTrackLink};
	use crate::artist_window::{LIST, WINDOW};
	use crate::spotify_menu::SpotifyGroup;
	use crate::testing::{
		ALBUM_ID, BOTH_GETTYS, EPISODE, EPISODE_ID, GETTY_TRACK, LOCAL, NO_FIELDS, OTHER_TRACK,
		TRACK_ID, choose, command, entry, episode, getty_track, installed_api,
		installed_api_and_backend, installed_clipboard, other_track, press, wait_until,
	};

	const GREYED: u32 = FLAG_DISABLED | FLAG_GRAYED;

	/// What foobar2000 stores for the episode "Singing the Psalms".
	const PSALMS: FakeFields<'static> =
		&[("ARTIST", &["Sing! Podcast"]), ("TITLE", &["Singing the Psalms"])];

	fn select(tracks: &[(&str, FakeFields<'_>)]) -> FakeHandleList {
		*FakeHandleList::with_meta(tracks)
	}

	/// The copy entries the Spotify submenu shows for `data`, in menu order, with their flags.
	fn shown(data: &FakeHandleList) -> Vec<(String, u32)> {
		[
			command::<CopyTrackLink>().instantiate(data).node().display(data),
			command::<CopyAlbumLink>().instantiate(data).node().display(data),
			command::<CopyArtistLink>().instantiate(data).node().display(data),
			command::<CopyEpisodeLink>().instantiate(data).node().display(data),
			command::<CopyShowLink>().instantiate(data).node().display(data),
		]
		.into_iter()
		.flatten()
		.collect()
	}

	/// The Sing! Podcast show.
	fn sing_podcast() -> SpotifyId {
		SpotifyId::from_raw(&[0x5a; 16]).unwrap()
	}

	#[test]
	fn each_copy_entry_has_its_name_place_and_pinned_guid() {
		let entries = [
			(
				command::<CopyTrackLink>(),
				0x0a74113a_1510_4392_b2f2_3aeec5d8f077,
				"Copy track link",
				"Copies the web links of the selected Spotify tracks.",
				4.0,
			),
			(
				command::<CopyAlbumLink>(),
				0xba7a2da9_4a9c_40f2_b1c5_d4582a98bb75,
				"Copy album link",
				"Copies the web link of the selected Spotify track's album.",
				5.0,
			),
			(
				command::<CopyArtistLink>(),
				0x3c47af15_b7e2_4eac_b45c_5de880819385,
				"Copy artist link…",
				"Copies the web link of the selected Spotify track's artist, or lists its artists to pick from.",
				6.0,
			),
			(
				command::<CopyEpisodeLink>(),
				0x6bd3a0cd_dc10_43b9_8a0a_08860184ee36,
				"Copy episode link",
				"Copies the web links of the selected Spotify episodes.",
				7.0,
			),
			(
				command::<CopyShowLink>(),
				0xde87894a_d1a9_4cae_b05c_02c51609cddb,
				"Copy show link",
				"Copies the web link of the selected Spotify episode's show.",
				8.0,
			),
		];
		let data = select(&[(GETTY_TRACK, BOTH_GETTYS)]);
		for (entry, guid, name, description, sort_priority) in entries {
			assert_eq!(entry.guid(), Guid::from_u128(guid), "{name}");
			assert_eq!(entry.name(), name);
			assert_eq!(entry.description().as_deref(), Some(description), "{name}");
			assert_eq!(entry.parent(), SpotifyGroup::GUID, "{name}");
			assert_eq!(entry.sort_priority(), sort_priority, "{name}");
			assert_eq!(entry.enabled_state(), ENABLED_DEFAULT_ON, "{name}");
			assert!(entry.instantiate(&data).node().is_mappable_shortcut(), "{name}");
		}
	}

	#[test]
	fn a_track_shows_track_album_and_artist_copies() {
		let data = select(&[(LOCAL, NO_FIELDS), (GETTY_TRACK, BOTH_GETTYS)]);
		assert_eq!(
			shown(&data),
			[
				entry("Copy track link", 0),
				entry("Copy album link", 0),
				entry("Copy artist link…", 0)
			]
		);
	}

	#[test]
	fn an_episode_shows_episode_and_show_copies() {
		let data = select(&[(EPISODE, PSALMS)]);
		assert_eq!(shown(&data), [entry("Copy episode link", 0), entry("Copy show link", 0)]);
	}

	#[test]
	fn several_tracks_keep_copy_track_link_enabled_and_grey_album_and_artist() {
		let tracks = select(&[(GETTY_TRACK, BOTH_GETTYS), (OTHER_TRACK, BOTH_GETTYS)]);
		assert_eq!(
			shown(&tracks),
			[
				entry("Copy track link", 0),
				entry("Copy album link", GREYED),
				entry("Copy artist link…", GREYED)
			]
		);
		let mixed = select(&[(EPISODE, PSALMS), (GETTY_TRACK, BOTH_GETTYS)]);
		assert_eq!(
			shown(&mixed),
			[
				entry("Copy track link", 0),
				entry("Copy album link", GREYED),
				entry("Copy artist link…", GREYED),
				entry("Copy episode link", 0),
				entry("Copy show link", GREYED),
			]
		);
	}

	#[test]
	fn copy_track_link_copies_each_selected_track_once_in_order() {
		let api = installed_api();
		let clipboard = installed_clipboard();
		press::<CopyTrackLink>(&select(&[
			(OTHER_TRACK, BOTH_GETTYS),
			(GETTY_TRACK, BOTH_GETTYS),
			(OTHER_TRACK, BOTH_GETTYS),
			(EPISODE, PSALMS),
			(LOCAL, BOTH_GETTYS),
		]));
		let (other, getty) = (other_track().web_url(), getty_track().web_url());
		assert_eq!(clipboard.texts(), [format!("{other}\r\n{getty}")]);
		assert_eq!(api.console_lines(), ["foo_librespot: copied the links of 2 tracks"]);
		assert!(api.popups().is_empty());
	}

	#[test]
	fn one_track_is_named_by_its_title() {
		let api = installed_api();
		let clipboard = installed_clipboard();
		choose::<CopyTrackLink>(&select(&[(GETTY_TRACK, BOTH_GETTYS), (GETTY_TRACK, BOTH_GETTYS)]));
		assert_eq!(clipboard.texts(), [format!("https://open.spotify.com/track/{TRACK_ID}")]);
		assert_eq!(
			api.console_lines(),
			["foo_librespot: copied the track link of In Christ Alone"]
		);
	}

	#[test]
	fn copy_episode_link_copies_only_episodes() {
		let api = installed_api();
		let clipboard = installed_clipboard();
		press::<CopyEpisodeLink>(&select(&[
			(GETTY_TRACK, BOTH_GETTYS),
			(EPISODE, PSALMS),
			(LOCAL, NO_FIELDS),
		]));
		assert_eq!(clipboard.texts(), [format!("https://open.spotify.com/episode/{EPISODE_ID}")]);
		assert_eq!(
			api.console_lines(),
			["foo_librespot: copied the episode link of Singing the Psalms"]
		);
	}

	#[test]
	fn copy_album_link_copies_once_the_lookup_answers() {
		let (api, fake) = installed_api_and_backend();
		let clipboard = installed_clipboard();
		press::<CopyAlbumLink>(&select(&[(GETTY_TRACK, BOTH_GETTYS)]));
		wait_until(|| api.run_main_thread() > 0);
		assert_eq!(fake.related_calls(), [(getty_track(), Related::Album)]);
		assert_eq!(clipboard.texts(), [format!("https://open.spotify.com/album/{ALBUM_ID}")]);
		assert_eq!(
			api.console_lines(),
			["foo_librespot: copied the album link of In Christ Alone"]
		);
		assert!(api.location_requests().is_empty());
	}

	#[test]
	fn copy_artist_link_for_two_stored_artists_lists_them_in_copy_mode() {
		let (api, fake) = installed_api_and_backend();
		installed_clipboard();
		choose::<CopyArtistLink>(&select(&[(GETTY_TRACK, BOTH_GETTYS)]));
		let dialog = WINDOW.current().expect("the artist window is open");
		assert_eq!(dialog.title(), "Copy a Spotify artist's link");
		assert_eq!(fake.related_calls(), [(getty_track(), Related::Artist)]);
		wait_until(|| api.run_main_thread() > 0);
		pump_messages();
		assert_eq!(WINDOW.current(), Some(dialog));
		assert_eq!(dialog.title(), "Copy a Spotify artist's link");
		assert_eq!(dialog.text(IDOK), "&Copy");
		assert_eq!(dialog.list_texts(LIST), ["Keith Getty", "Kristyn Getty"]);
		destroy(dialog);
	}

	#[test]
	fn copy_show_link_copies_the_show() {
		let (api, fake) = installed_api_and_backend();
		let clipboard = installed_clipboard();
		fake.related_with(|_, _| {
			Ok(Found::One(Opened::new("Sing! Podcast", LinkKind::Show, sing_podcast())))
		});
		press::<CopyShowLink>(&select(&[(EPISODE, PSALMS)]));
		wait_until(|| api.run_main_thread() > 0);
		assert_eq!(fake.related_calls(), [(episode(), Related::Show)]);
		let show = format!("https://open.spotify.com/show/{}", sing_podcast().to_base62());
		assert_eq!(clipboard.texts(), [show]);
		assert_eq!(
			api.console_lines(),
			["foo_librespot: copied the show link of Singing the Psalms"]
		);
	}

	#[test]
	fn a_key_with_nothing_fitting_says_what_to_select() {
		let (api, fake) = installed_api_and_backend();
		let clipboard = installed_clipboard();
		press::<CopyTrackLink>(&select(&[(EPISODE, PSALMS)]));
		press::<CopyEpisodeLink>(&select(&[(LOCAL, NO_FIELDS)]));
		press::<CopyAlbumLink>(&select(&[(GETTY_TRACK, BOTH_GETTYS), (OTHER_TRACK, BOTH_GETTYS)]));
		let popup = |title: &str, message: &str| {
			(title.to_owned(), message.to_owned(), PopupIcon::Information)
		};
		assert_eq!(
			api.popups(),
			[
				popup("Copy track link", "Select a Spotify track first."),
				popup("Copy episode link", "Select a Spotify episode first."),
				popup("Copy album link", "Select one Spotify track first."),
			]
		);
		assert!(clipboard.texts().is_empty());
		assert!(fake.related_calls().is_empty());
	}
}
