//! foo_librespot: a foobar2000 component that plays Spotify tracks, albums, playlists and
//! podcasts through librespot.

mod account;
mod advanced;
mod art;
mod artist_window;
mod backend;
mod clipboard;
mod copy_menu;
mod errors;
mod fields;
mod first_use;
mod input;
mod library_watch;
mod lifecycle;
mod link_list;
mod links;
mod logging;
mod login;
mod login_window;
mod open_playlist;
mod playing_menu;
mod playlist_menu;
mod playlist_save;
mod playlist_window;
mod prefs;
mod related;
mod search_history;
mod search_window;
mod settings;
mod spotify_menu;
mod status_line;
mod tabs;
#[cfg(test)]
mod testing;
mod window;
mod worker;

use foxide2k::advconfig::{advconfig_branch_factory, advconfig_checkbox_factory};
use foxide2k::album_art::album_art_factory;
use foxide2k::component::Factory;
use foxide2k::contextmenu::{context_menu_command_factory, context_menu_group_factory};
use foxide2k::filesystem_service::filesystem_factory;
use foxide2k::initquit::{InitQuit, InitQuitService};
use foxide2k::input::input_factory;
use foxide2k::mainmenu::{mainmenu_command_factory, mainmenu_popup_factory};
use foxide2k::playlist_loader::playlist_loader_factory;
use foxide2k::preferences::preferences_page_factory;
use foxide2k::service::Singleton;

const ABOUT: &str = "Plays Spotify tracks, albums, playlists and podcasts. Paste or drag a Spotify link to add them. Needs Spotify Premium.

Built on librespot (MIT licence), an unofficial Spotify client: Spotify can change its service at any time in a way that stops it working.";

struct Startup;

impl InitQuit for Startup {
	fn on_init(&self) {
		logging::init();
		tracing::info!("loaded (Foxide2k {})", foxide2k::VERSION);
		if let Some(hint) = errors::youtube_hint(&foxide2k::host::host().loaded_components()) {
			foxide2k::console::print(&format!("foo_librespot: {hint}"));
		}
	}

	fn on_quit(&self) {
		backend::shutdown();
	}
}

static STARTUP: Singleton<InitQuitService<Startup>> = Singleton::new(InitQuitService::new(Startup));

foxide2k::component! {
	name: "Spotify integration using librespot",
	version: env!("CARGO_PKG_VERSION"),
	about: ABOUT,
	services: [
		Factory::init_quit(&STARTUP),
		input_factory::<input::SpotifyInput>(),
		filesystem_factory::<links::SpotifyFilesystem>(),
		playlist_loader_factory::<links::SpotifyLoader>(),
		album_art_factory::<art::SpotifyArt>(),
		preferences_page_factory::<prefs::SpotifyPage>(),
		advconfig_branch_factory::<advanced::SpotifyBranch>(),
		advconfig_checkbox_factory::<advanced::DetailedLogging>(),
		mainmenu_popup_factory::<open_playlist::SpotifyMenu>(),
		mainmenu_command_factory::<open_playlist::OpenPlaylist>(),
		mainmenu_popup_factory::<playing_menu::PlayingTrack>(),
		mainmenu_command_factory::<playing_menu::PlayingAlbum>(),
		mainmenu_command_factory::<playing_menu::PlayingArtist>(),
		mainmenu_command_factory::<playing_menu::PlayingRadio>(),
		mainmenu_command_factory::<playing_menu::PlayingShow>(),
		mainmenu_command_factory::<playing_menu::PlayingCopyTrackLink>(),
		mainmenu_command_factory::<playing_menu::PlayingCopyAlbumLink>(),
		mainmenu_command_factory::<playing_menu::PlayingCopyArtistLink>(),
		mainmenu_command_factory::<playing_menu::PlayingCopyEpisodeLink>(),
		mainmenu_command_factory::<playing_menu::PlayingCopyShowLink>(),
		mainmenu_command_factory::<playing_menu::PlayingAddToPlaylist>(),
		mainmenu_popup_factory::<search_window::ViewSpotifyMenu>(),
		mainmenu_command_factory::<search_window::SearchSpotify>(),
		context_menu_group_factory::<spotify_menu::SpotifyGroup>(),
		context_menu_command_factory::<spotify_menu::OpenAlbum>(),
		context_menu_command_factory::<spotify_menu::OpenArtist>(),
		context_menu_command_factory::<spotify_menu::TrackRadio>(),
		context_menu_command_factory::<spotify_menu::OpenShow>(),
		context_menu_command_factory::<copy_menu::CopyTrackLink>(),
		context_menu_command_factory::<copy_menu::CopyAlbumLink>(),
		context_menu_command_factory::<copy_menu::CopyArtistLink>(),
		context_menu_command_factory::<copy_menu::CopyEpisodeLink>(),
		context_menu_command_factory::<copy_menu::CopyShowLink>(),
		context_menu_command_factory::<playlist_menu::AddToPlaylist>(),
	],
}
