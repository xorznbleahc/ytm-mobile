//! YouTube Music's pages (Home, albums, playlists, artists, search), read from its answers.
//!
//! Adapted from ytm-rs (`ytm.rs`, `model.rs`), GPL-3.0.

use serde_json::Value;

use crate::settings::{HOME_VIDEOS, Settings};
use crate::versions::moving;
use crate::yt::{Track, arr};

pub const HOME: &str = "FEmusic_home";
pub const CHARTS: &str = "FEmusic_charts";
/// What Search shows before anything is searched for.
pub const EXPLORE: &str = "FEmusic_explore";
/// The signed-in account's own pages, as Library's chips have them.
pub const LIBRARY: [(&str, &str); 4] = [
    ("Playlists", "FEmusic_liked_playlists"),
    ("Songs", "FEmusic_liked_videos"),
    ("Albums", "FEmusic_liked_albums"),
    ("Artists", "FEmusic_library_corpus_artists"),
];

/// A page by its browse ID: Home, an album's "MPRE…", a playlist's "VL…", an artist's "UC…".
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Browse {
    pub id: String,
    /// Which part of it, such as a mood's Home.
    pub params: Option<String>,
}

impl Browse {
    pub fn new(id: impl Into<String>) -> Self {
        Self { id: id.into(), params: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Song(Track),
    Page(Browse),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub title: String,
    pub subtitle: String,
    pub cover: Option<String>,
    /// Artists are shown as circles.
    pub round: bool,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Items {
    Songs(Vec<Track>),
    Cards(Vec<Card>),
    /// Cards down the page, two to a row.
    Grid(Vec<Card>),
    /// Plain buttons to other pages, such as moods and genres.
    Links(Vec<Link>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub title: String,
    /// Of the stripe at its left, where it has one.
    pub color: Option<[u8; 3]>,
    pub page: Browse,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shelf {
    /// The small line above the title.
    pub strap: Option<String>,
    /// Empty when it has none.
    pub title: String,
    pub items: Items,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub title: String,
    pub selected: bool,
    pub page: Browse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Home,
    /// Shelves under a title: charts, a mood, new releases.
    Titled,
    Album,
    Playlist,
    Artist,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    pub cover: Option<String>,
    pub chips: Vec<Chip>,
    pub tracks: Vec<Track>,
    pub shelves: Vec<Shelf>,
    /// Asks for what comes after; taken while that's on its way.
    pub more: Option<String>,
}

/// What a search found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub top: Option<Card>,
    pub songs: Vec<Track>,
    pub shelves: Vec<Shelf>,
}

pub fn page(v: &Value) -> Option<Page> {
    let two = &v["contents"]["twoColumnBrowseResultsRenderer"];
    if two.is_object() {
        return list(two);
    }
    let sections = &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"];
    let mut page = Page { shelves: shelves(&sections["contents"]), more: continuation(sections), ..Default::default() };
    if let Some(title) = text(&v["header"]["musicHeaderRenderer"]["title"]) {
        (page.kind, page.title) = (Kind::Titled, title);
    }
    if let Some(h) = ["musicImmersiveHeaderRenderer", "musicVisualHeaderRenderer"].iter().map(|k| &v["header"][*k]).find(|h| h.is_object()) {
        page.kind = Kind::Artist;
        page.title = text(&h["title"])?;
        page.subtitle = text(&h["monthlyListenerCount"])
            .or_else(|| text(&h["subscriptionButton"]["subscribeButtonRenderer"]["subscriberCountText"]).map(|n| format!("{n} subscribers")))
            .unwrap_or_default();
        page.cover = cover(&h["thumbnail"]);
        page.tracks = arr(&sections["contents"]).iter().map(|s| rows(&s["musicShelfRenderer"]["contents"])).find(|t| !t.is_empty()).unwrap_or_default();
        return Some(page);
    }
    page.chips = arr(&sections["header"]["chipCloudRenderer"]["chips"])
        .iter()
        .map(|c| &c["chipCloudChipRenderer"])
        .filter_map(|c| {
            let selected = c["isSelected"] == true;
            // The selected one leads back to the whole of Home.
            let go = if selected { &c["onDeselectedCommand"] } else { &c["navigationEndpoint"] };
            let title = text(&c["text"]).filter(|t| t != "Podcasts")?;
            Some(Chip { title, selected, page: Browse { id: HOME.into(), params: go["browseEndpoint"]["params"].as_str().map(str::to_owned) } })
        })
        .collect();
    (!page.shelves.is_empty()).then_some(page)
}

/// One of `LIBRARY`'s pages. `None` when it's in no form known; a library with nothing in
/// it says so in a message, and is an empty page.
pub fn library(v: &Value) -> Option<Page> {
    let sections = &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"];
    let contents = arr(&sections["contents"]);
    let list = contents.iter().find_map(|s| [&s["gridRenderer"], &s["musicShelfRenderer"]].into_iter().find(|l| l.is_object()));
    let empty = contents.iter().any(|s| s["itemSectionRenderer"]["contents"][0]["messageRenderer"].is_object());
    let Some(list) = list else { return empty.then(Page::default) };
    let items = [arr(&list["items"]), arr(&list["contents"])].concat();
    let (tracks, cards) = (rows(&list["contents"]), grid(&items));
    let shelves = if tracks.is_empty() && !cards.is_empty() { vec![Shelf { strap: None, title: String::new(), items: Items::Grid(cards) }] } else { vec![] };
    Some(Page { tracks, shelves, more: continuation(list).or_else(|| last_token(&items)), ..Default::default() })
}

/// Take the songs and artists Settings hides out of a page, and the videos out of Home.
pub fn hide(page: &mut Page, settings: &Settings) {
    page.tracks.retain(|t| !settings.hides(t));
    hide_shelves(&mut page.shelves, settings);
    if page.kind == Kind::Home && !settings.on(HOME_VIDEOS) {
        page.shelves.retain_mut(|s| match &mut s.items {
            Items::Songs(songs) => {
                songs.retain(|t| !t.video);
                !songs.is_empty()
            }
            Items::Cards(cards) | Items::Grid(cards) => {
                cards.retain(|c| !matches!(&c.target, Target::Song(t) if t.video));
                !cards.is_empty()
            }
            Items::Links(_) => true,
        });
    }
}

pub fn hide_shelves(shelves: &mut Vec<Shelf>, settings: &Settings) {
    shelves.retain_mut(|s| match &mut s.items {
        Items::Songs(songs) => {
            songs.retain(|t| !settings.hides(t));
            !songs.is_empty()
        }
        Items::Cards(cards) | Items::Grid(cards) => {
            cards.retain(|c| shows(c, settings));
            !cards.is_empty()
        }
        Items::Links(_) => true,
    });
}

pub fn shows(c: &Card, settings: &Settings) -> bool {
    match &c.target {
        Target::Song(t) => !settings.hides(t),
        Target::Page(page) => !settings.hides_artist(&page.id),
    }
}

/// What comes after a page: its songs or shelves, added to it.
pub fn add_more(page: &mut Page, v: &Value) {
    let added = arr(&v["onResponseReceivedActions"][0]["appendContinuationItemsAction"]["continuationItems"]);
    let after = &v["continuationContents"];
    let home = &after["sectionListContinuation"];
    let lists = ["musicPlaylistShelfContinuation", "musicShelfContinuation", "gridContinuation"].map(|k| &after[k]);
    let items: Vec<Value> = lists.iter().flat_map(|l| arr(&l["contents"]).iter().chain(arr(&l["items"]))).chain(added).cloned().collect();
    page.shelves.extend(shelves(&home["contents"]));
    // A grid goes on as a grid, a list of songs as one.
    if let Some(Shelf { items: Items::Grid(cards), .. }) = page.shelves.last_mut() {
        cards.extend(grid(&items));
    } else {
        page.tracks.extend(items.iter().filter_map(|i| song(&i["musicResponsiveListItemRenderer"])));
    }
    page.more = continuation(home).or_else(|| lists.iter().find_map(|l| continuation(l))).or_else(|| last_token(&items));
}

/// An album or a playlist.
fn list(two: &Value) -> Option<Page> {
    let c = &two["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0];
    let h = [&c["musicResponsiveHeaderRenderer"], &c["musicEditablePlaylistDetailHeaderRenderer"]["header"]["musicResponsiveHeaderRenderer"]].into_iter().find(|h| h.is_object())?;
    let title = text(&h["title"])?;
    let shelf = &two["secondaryContents"]["sectionListRenderer"]["contents"][0];
    let playlist = shelf["musicPlaylistShelfRenderer"].is_object();
    let shelf = if playlist { &shelf["musicPlaylistShelfRenderer"] } else { &shelf["musicShelfRenderer"] };
    let owner = text(&h["straplineTextOne"]).or_else(|| h["facepile"]["avatarStackViewModel"]["text"]["content"].as_str().map(str::to_owned));
    let cover = cover(&h["thumbnail"]);
    let mut tracks = rows(&shelf["contents"]);
    if !playlist {
        // What the header says already, its rows leave out.
        let artist = arr(&h["straplineTextOne"]["runs"]).iter().find_map(|r| opens(r, "ARTIST"));
        for t in &mut tracks {
            if t.artists.is_empty() {
                t.artists = owner.clone().unwrap_or_default();
            }
            t.artist_id = t.artist_id.take().or_else(|| artist.clone());
            t.album.get_or_insert_with(|| title.clone());
            t.cover = t.cover.take().or_else(|| cover.clone());
        }
    }
    // "Album • 2013", or a playlist's "Playlist • 2024" and "50 songs • 3 hours".
    let about = text(&h[if playlist { "secondSubtitle" } else { "subtitle" }]);
    Some(Page {
        kind: if playlist { Kind::Playlist } else { Kind::Album },
        title,
        subtitle: owner.into_iter().chain(about).collect::<Vec<_>>().join(" • "),
        cover,
        tracks,
        more: continuation(shelf).or_else(|| last_token(arr(&shelf["contents"]))),
        ..Default::default()
    })
}

/// The songs of a search for songs.
pub fn songs(v: &Value) -> Vec<Track> {
    results(v).iter().flat_map(|s| rows(&s["musicShelfRenderer"]["contents"])).collect()
}

/// The pages of a search for one kind of them.
pub fn cards(v: &Value) -> Vec<Card> {
    results(v).iter().flat_map(|s| arr(&s["musicShelfRenderer"]["contents"])).filter_map(|i| row_card(&i["musicResponsiveListItemRenderer"])).collect()
}

/// The top result of a search for anything, and the playlists it found.
pub fn lead(v: &Value) -> (Option<Card>, Vec<Card>) {
    let sections = results(v);
    let top = sections.iter().find_map(|s| {
        let r = &s["musicCardShelfRenderer"];
        let title = &r["title"]["runs"][0]["navigationEndpoint"];
        card(text(&r["title"])?, text(&r["subtitle"]).unwrap_or_default(), cover(&r["thumbnail"]), if title.is_null() { &r["onTap"] } else { title }, &r["subtitle"])
    });
    let all = sections.iter().flat_map(|s| arr(&s["itemSectionRenderer"]["contents"]).iter().chain(arr(&s["musicShelfRenderer"]["contents"])));
    let playlists = all.map(|i| &i["musicResponsiveListItemRenderer"]).filter(|r| page_type(r).is_some_and(|t| t.ends_with("_PLAYLIST"))).filter_map(row_card);
    (top, playlists.collect())
}

fn results(v: &Value) -> &[Value] {
    arr(&v["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"])
}

fn shelves(sections: &Value) -> Vec<Shelf> {
    arr(sections)
        .iter()
        .filter_map(|s| {
            let g = &s["gridRenderer"];
            if g.is_object() {
                let (links, cards) = (links(&g["items"]), grid(arr(&g["items"])));
                let items = if links.is_empty() { Items::Grid(cards) } else { Items::Links(links) };
                let title = text(&g["header"]["gridHeaderRenderer"]["title"]).unwrap_or_default();
                return (!matches!(&items, Items::Grid(c) if c.is_empty())).then_some(Shelf { strap: None, title, items });
            }
            let r = &s["musicCarouselShelfRenderer"];
            let h = &r["header"]["musicCarouselShelfBasicHeaderRenderer"];
            let mut links = links(&r["contents"]);
            if !links.is_empty() {
                // Explore's moods: their own page has them all.
                links.truncate(8);
                return Some(Shelf { strap: None, title: text(&h["title"])?, items: Items::Links(links) });
            }
            let songs = rows(&r["contents"]);
            let items = if songs.is_empty() {
                Items::Cards(grid(arr(&r["contents"])))
            } else {
                Items::Songs(songs)
            };
            let empty = matches!(&items, Items::Cards(c) if c.is_empty());
            (!empty).then_some(Shelf { strap: text(&h["strapline"]), title: text(&h["title"])?, items })
        })
        .collect()
}

fn rows(items: &Value) -> Vec<Track> {
    arr(items).iter().filter_map(|i| song(&i["musicResponsiveListItemRenderer"])).collect()
}

/// Cards, in either form they come in.
fn grid(items: &[Value]) -> Vec<Card> {
    items.iter().filter_map(|i| tile(&i["musicTwoRowItemRenderer"]).or_else(|| row_card(&i["musicResponsiveListItemRenderer"]))).collect()
}

fn links(items: &Value) -> Vec<Link> {
    let link = |i: &Value| {
        let b = &i["musicNavigationButtonRenderer"];
        let go = &b["clickCommand"]["browseEndpoint"];
        let color = b["solid"]["leftStripeColor"].as_u64().map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]);
        let page = Browse { id: go["browseId"].as_str()?.to_owned(), params: go["params"].as_str().map(str::to_owned) };
        Some(Link { title: text(&b["buttonText"])?, color, page })
    };
    arr(items).iter().filter_map(link).collect()
}

/// The queue in the answer about what plays after a song.
pub fn panel(v: &Value) -> &[Value] {
    arr(&v["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["musicQueueRenderer"]["content"]["playlistPanelRenderer"]["contents"])
}

/// The songs of a song's radio, itself the first.
pub fn radio(v: &Value) -> Vec<Track> {
    let own = |i: &Value| {
        let r = if i["playlistPanelVideoWrapperRenderer"].is_object() { &i["playlistPanelVideoWrapperRenderer"]["primaryRenderer"] } else { i };
        panel_song(&r["playlistPanelVideoRenderer"])
    };
    panel(v).iter().filter_map(own).collect()
}

pub fn panel_song(r: &Value) -> Option<Track> {
    let runs = || arr(&r["longBylineText"]["runs"]).iter();
    let named: Vec<&str> = runs().filter(|run| opens(run, "ARTIST").is_some()).filter_map(|run| run["text"].as_str()).collect();
    let (video, official) = moving(&[&r["navigationEndpoint"]]);
    Some(Track {
        id: r["videoId"].as_str()?.to_owned(),
        title: text(&r["title"])?,
        artists: if named.is_empty() { runs().next().and_then(|run| run["text"].as_str()).unwrap_or_default().to_owned() } else { named.join(", ") },
        artist_id: runs().find_map(|run| opens(run, "ARTIST")),
        album: runs().find(|run| opens(run, "ALBUM").is_some()).and_then(|run| run["text"].as_str()).map(str::to_owned),
        duration: text(&r["lengthText"]).as_deref().and_then(seconds),
        cover: arr(&r["thumbnail"]["thumbnails"]).last().and_then(|t| t["url"].as_str()).map(str::to_owned),
        explicit: explicit(r),
        plays: None,
        video,
        official,
    })
}

/// A channel of the signed-in Google account, with its library and likes.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub handle: Option<String>,
    /// None for the account's own.
    pub page_id: Option<String>,
}

/// The account switcher's channels: the account's own, then the brand channels it manages.
/// Other Google accounts signed in on the same page can't be acted as, nor can their
/// channels, so they're left out; without the selected account, all are.
pub fn channels(v: &Value) -> Vec<Channel> {
    fn items<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(m) => m.iter().for_each(|(k, x)| if k == "accountItem" { out.push(x) } else { items(x, out) }),
            Value::Array(a) => a.iter().for_each(|x| items(x, out)),
            _ => {}
        }
    }
    let plain = |v: &Value| v["simpleText"].as_str().map(str::to_owned).or_else(|| text(v)).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let mut found = Vec::new();
    items(v, &mut found);
    // Whether it's selected, the sign-in it belongs to, and the channel.
    let listed: Vec<(bool, Option<&str>, Channel)> = found
        .into_iter()
        .filter_map(|i| {
            let tokens = arr(&i["serviceEndpoint"]["selectActiveIdentityEndpoint"]["supportedTokens"]);
            // "<page>||<manager>" for a brand channel, "<account>||" for an account's own.
            let login = tokens.iter().find_map(|t| t["datasyncIdToken"]["datasyncIdToken"].as_str()).and_then(|d| d.split_once("||"));
            let login = login.map(|(page, manager)| if manager.is_empty() { page } else { manager }).filter(|l| !l.is_empty());
            let page_id = tokens.iter().find_map(|t| t["pageIdToken"]["pageId"].as_str()).map(str::to_owned);
            let handle = plain(&i["channelHandle"]).or_else(|| plain(&i["accountByline"]).filter(|b| b.starts_with('@')));
            Some((i["isSelected"] == true, login, Channel { name: plain(&i["accountName"])?, handle, page_id }))
        })
        .collect();
    let Some((_, login, own)) = listed.iter().find(|(selected, _, c)| *selected && c.page_id.is_none()) else { return vec![] };
    let alone = listed.iter().filter(|(.., c)| c.page_id.is_none()).count() == 1;
    let theirs = |l: &Option<&str>| if l.is_some() && login.is_some() { l == login } else { alone };
    std::iter::once(own).chain(listed.iter().filter(|(_, l, c)| c.page_id.is_some() && theirs(l)).map(|(.., c)| c)).cloned().collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Rating {
    #[default]
    None,
    Like,
    Dislike,
}

/// How the account rated a song, from the answer about what plays after it.
pub fn rating(v: &Value, id: &str) -> Option<Rating> {
    let status = arr(&v["playerOverlays"]["playerOverlayRenderer"]["actions"]).iter().map(|a| &a["likeButtonRenderer"]).find(|b| b["target"]["videoId"] == id)?;
    match status["likeStatus"].as_str()? {
        "LIKE" => Some(Rating::Like),
        "DISLIKE" => Some(Rating::Dislike),
        _ => Some(Rating::None),
    }
}

fn explicit(r: &Value) -> bool {
    arr(&r["badges"]).iter().any(|b| b["musicInlineBadgeRenderer"]["icon"]["iconType"] == "MUSIC_EXPLICIT_BADGE")
}

/// A square or round card in a shelf.
fn tile(r: &Value) -> Option<Card> {
    card(text(&r["title"])?, text(&r["subtitle"]).unwrap_or_default(), cover(&r["thumbnailRenderer"]), &r["navigationEndpoint"], &r["subtitle"])
}

/// A row that opens a page, as a card.
fn row_card(r: &Value) -> Option<Card> {
    let about = column(r, 1);
    let mut card = card(text(column(r, 0))?, text(about).unwrap_or_default(), cover(&r["thumbnail"]), &r["navigationEndpoint"], about)?;
    if card.round
        && let Some(rest) = card.subtitle.strip_prefix("Artist • ")
    {
        card.subtitle = rest.to_owned();
    }
    Some(card)
}

/// `nav` is what it opens, `about` its subtitle, which links a song's artists.
fn card(title: String, subtitle: String, cover: Option<String>, nav: &Value, about: &Value) -> Option<Card> {
    let target = if let Some(id) = nav["watchEndpoint"]["videoId"].as_str() {
        let named: Vec<&Value> = arr(&about["runs"]).iter().filter(|r| opens(r, "ARTIST").is_some()).collect();
        let artists = named.iter().filter_map(|r| r["text"].as_str()).collect::<Vec<_>>().join(", ");
        let (video, official) = moving(&[nav]);
        Target::Song(Track {
            id: id.to_owned(),
            title: title.clone(),
            artists: if artists.is_empty() { subtitle.clone() } else { artists },
            artist_id: named.first().and_then(|r| opens(r, "ARTIST")),
            cover: cover.clone(),
            video,
            official,
            ..Default::default()
        })
    } else if let Some(id) = nav["watchPlaylistEndpoint"]["playlistId"].as_str() {
        Target::Page(Browse::new(format!("VL{id}")))
    } else {
        let kind = page_type(nav)?;
        let known = ["_ALBUM", "_AUDIOBOOK", "_ARTIST", "_USER_CHANNEL", "_PLAYLIST"].iter().any(|k| kind.ends_with(k));
        Target::Page(Browse::new(nav["browseEndpoint"]["browseId"].as_str().filter(|_| known)?))
    };
    let round = page_type(nav).is_some_and(|t| t.ends_with("_ARTIST") || t.ends_with("_USER_CHANNEL"));
    Some(Card { title, subtitle, cover, round, target })
}

/// A song's row, wherever it's listed.
fn song(r: &Value) -> Option<Track> {
    // Hidden, deleted, or not for this country: YouTube won't play it.
    if r["musicItemRendererDisplayPolicy"] == "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT" {
        return None;
    }
    let title = text(column(r, 0))?;
    let id = r["playlistItemData"]["videoId"].as_str().or_else(|| column(r, 0)["runs"][0]["navigationEndpoint"]["watchEndpoint"]["videoId"].as_str())?.to_owned();
    // The second column: "Artist & Artist • Album • 3:22", or less of it.
    let line = text(column(r, 1)).unwrap_or_default();
    let mut parts: Vec<&str> = line.split(" • ").map(str::trim).filter(|p| !p.is_empty() && !["Song", "Video"].contains(p)).collect();
    let mut duration = parts.last().and_then(|p| seconds(p));
    if duration.is_some() {
        parts.pop();
    }
    // Lists have the length, the album and the plays in columns of their own.
    duration = duration.or_else(|| seconds(&text(&r["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"])?));
    let counts = |s: &str| s.ends_with(" plays") || s.ends_with(" views");
    let later: Vec<String> = (2..arr(&r["flexColumns"]).len()).filter_map(|i| text(column(r, i))).collect();
    let runs = || arr(&r["flexColumns"]).iter().flat_map(|c| arr(&c["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"]));
    let linked = runs().find(|run| opens(run, "ALBUM").is_some()).and_then(|run| run["text"].as_str());
    let plays = parts.iter().copied().chain(later.iter().map(String::as_str)).find(|p| counts(p)).map(str::to_owned);
    let (video, official) = moving(&[&r["overlay"], &r["flexColumns"], &r["navigationEndpoint"]]);
    Some(Track {
        id,
        title,
        artists: parts.first().filter(|p| !counts(p)).map(|p| p.to_string()).unwrap_or_default(),
        artist_id: runs().find_map(|run| opens(run, "ARTIST")),
        album: linked.or_else(|| parts.get(1).copied().filter(|p| !counts(p))).map(str::to_owned),
        duration,
        cover: cover(&r["thumbnail"]),
        plays,
        explicit: explicit(r),
        video,
        official,
    })
}

fn column(r: &Value, i: usize) -> &Value {
    &r["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]
}

fn text(v: &Value) -> Option<String> {
    let s: String = arr(&v["runs"]).iter().filter_map(|r| r["text"].as_str()).collect();
    (!s.is_empty()).then_some(s)
}

/// The largest picture there is.
fn cover(v: &Value) -> Option<String> {
    let r = if v["musicThumbnailRenderer"].is_object() { &v["musicThumbnailRenderer"] } else { &v["croppedSquareThumbnailRenderer"] };
    arr(&r["thumbnail"]["thumbnails"]).last()?["url"].as_str().map(str::to_owned)
}

fn page_type(v: &Value) -> Option<&str> {
    let nav = if v["navigationEndpoint"].is_null() { v } else { &v["navigationEndpoint"] };
    nav["browseEndpoint"]["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"].as_str()
}

/// The page a name in a line of text opens, when it's of this kind.
fn opens(run: &Value, kind: &str) -> Option<String> {
    page_type(run).filter(|t| t.strip_prefix("MUSIC_PAGE_TYPE_") == Some(kind))?;
    run["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().map(str::to_owned)
}

fn continuation(section: &Value) -> Option<String> {
    section["continuations"][0]["nextContinuationData"]["continuation"].as_str().map(str::to_owned)
}

fn last_token(items: &[Value]) -> Option<String> {
    items.last()?["continuationItemRenderer"]["continuationEndpoint"]["continuationCommand"]["token"].as_str().map(str::to_owned)
}

/// "3:22" → 202.
fn seconds(s: &str) -> Option<u32> {
    s.contains(':').then(|| s.split(':').try_fold(0u32, |acc, p| acc.checked_mul(60)?.checked_add(p.parse().ok()?))).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn account(name: &str, selected: bool, page: Option<&str>, login: &str) -> Value {
        let mut tokens = vec![json!({"datasyncIdToken": {"datasyncIdToken": login}})];
        tokens.extend(page.map(|p| json!({"pageIdToken": {"pageId": p}})));
        json!({"accountItem": {"accountName": {"simpleText": name}, "isSelected": selected, "serviceEndpoint": {"selectActiveIdentityEndpoint": {"supportedTokens": tokens}}}})
    }

    #[test]
    fn channels_are_the_accounts_own_then_its_brand_channels() {
        let v = json!({"actions": [
            account("Ada", true, None, "111||"), account("Ada Records", false, Some("900"), "900||111"),
            account("Bob", false, None, "222||"), account("Bob's Band", false, Some("902"), "902||222"),
        ]});
        let list = |v: &Value| channels(v).into_iter().map(|c| (c.name, c.page_id)).collect::<Vec<_>>();
        assert_eq!(list(&v), [("Ada".to_owned(), None), ("Ada Records".to_owned(), Some("900".to_owned()))]);
        assert!(list(&json!([account("Ada", false, None, "111||")])).is_empty());
        // Whose this brand channel is isn't said: this account's only when there's no other.
        let brand = account("Band", false, Some("902"), "");
        assert_eq!(list(&json!([account("Ada", true, None, "111||"), account("Bob", false, None, "222||"), brand])).len(), 1);
        assert_eq!(list(&json!([account("Ada", true, None, "111||"), brand])).len(), 2);
    }

    #[test]
    fn hidden_songs_and_artists_leave_a_page() {
        let mut settings = Settings::load();
        settings.hidden_songs.push(("a".into(), String::new()));
        settings.hidden_artists.push(("UC1".into(), String::new()));
        let song = |id: &str, artist: &str| Track { id: id.into(), artist_id: Some(artist.into()), ..Default::default() };
        let card = |target| Card { title: String::new(), subtitle: String::new(), cover: None, round: false, target };
        let shelf = |items| Shelf { strap: None, title: String::new(), items };
        let shelves = vec![shelf(Items::Songs(vec![song("a", "x")])), shelf(Items::Cards(vec![card(Target::Page(Browse::new("UC1"))), card(Target::Song(song("b", "x")))]))];
        let mut page = Page { tracks: vec![song("a", "x"), song("b", "UC1"), song("c", "x")], shelves, ..Default::default() };
        hide(&mut page, &settings);
        assert_eq!(page.tracks, [song("c", "x")]);
        assert!(matches!(&page.shelves[..], [Shelf { items: Items::Cards(c), .. }] if c.len() == 1));
    }

    fn link(text: &str, kind: &str, id: &str) -> Value {
        json!({"text": text, "navigationEndpoint": {"browseEndpoint": {"browseId": id, "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": format!("MUSIC_PAGE_TYPE_{kind}")}}}}})
    }

    fn row(columns: &[Value]) -> Value {
        let columns: Vec<Value> = columns.iter().map(|runs| json!({"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": runs}}})).collect();
        json!({"playlistItemData": {"videoId": "abc"}, "flexColumns": columns})
    }

    #[test]
    fn reads_a_song_row() {
        let t = |t: &str| json!({"text": t});
        let found = song(&row(&[json!([t("Title")]), json!([t("A"), t(" & "), t("B"), t(" • "), t("Album"), t(" • "), t("3:22")])])).unwrap();
        assert_eq!((found.title.as_str(), found.artists.as_str(), found.album.as_deref(), found.duration), ("Title", "A & B", Some("Album"), Some(202)));
        assert_eq!(song(&json!({})), None);

        let mut listed = row(&[json!([t("Title")]), json!([link("A", "ARTIST", "UC1")]), json!([link("LP", "ALBUM", "MPRE1")]), json!([t("13M plays")])]);
        listed["fixedColumns"] = json!([{"musicResponsiveListItemFixedColumnRenderer": {"text": {"runs": [t("1:02:03")]}}}]);
        let found = song(&listed).unwrap();
        assert_eq!((found.artist_id.as_deref(), found.album.as_deref(), found.plays.as_deref(), found.duration), (Some("UC1"), Some("LP"), Some("13M plays"), Some(3723)));
        listed["musicItemRendererDisplayPolicy"] = json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
        assert_eq!(song(&listed), None);
    }

    #[test]
    fn cards_open_what_they_show() {
        let artist = card("A".into(), String::new(), None, &link("", "ARTIST", "UC1")["navigationEndpoint"], &json!({})).unwrap();
        assert!(artist.round && artist.target == Target::Page(Browse::new("UC1")));
        let mix = card("Mix".into(), String::new(), None, &json!({"watchPlaylistEndpoint": {"playlistId": "RD1"}}), &json!({})).unwrap();
        assert_eq!(mix.target, Target::Page(Browse::new("VLRD1")));
        // A kind of page this app has no screen for.
        assert_eq!(card("P".into(), String::new(), None, &link("", "PODCAST_SHOW_DETAIL_PAGE", "MPSP1")["navigationEndpoint"], &json!({})), None);
    }

    /// Shaped as YouTube Music's answers of December 2026.
    #[test]
    fn a_library_is_songs_a_grid_or_empty() {
        let page = |section: Value| json!({"contents": {"singleColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [section]}}}}]}}});
        let more = json!([{"nextContinuationData": {"continuation": "next"}}]);
        let tile = |title: &str| json!({"musicTwoRowItemRenderer": {"title": {"runs": [{"text": title}]}, "navigationEndpoint": link("", "PLAYLIST", "VL1")["navigationEndpoint"]}});
        let mut lists = library(&page(json!({"gridRenderer": {"items": [tile("One")], "continuations": more}}))).unwrap();
        assert_eq!(lists.more.as_deref(), Some("next"));
        add_more(&mut lists, &json!({"continuationContents": {"gridContinuation": {"items": [tile("Two")]}}}));
        assert!(matches!(&lists.shelves[..], [Shelf { items: Items::Grid(c), .. }] if c.len() == 2) && lists.more.is_none());

        let song = json!({"musicResponsiveListItemRenderer": row(&[json!([{"text": "Title"}])])});
        let mut songs = library(&page(json!({"musicShelfRenderer": {"contents": [song], "continuations": more}}))).unwrap();
        add_more(&mut songs, &json!({"continuationContents": {"musicShelfContinuation": {"contents": [song]}}}));
        assert_eq!((songs.tracks.len(), songs.shelves.len()), (2, 0));

        let none = library(&page(json!({"itemSectionRenderer": {"contents": [{"messageRenderer": {}}]}}))).unwrap();
        assert!(none.tracks.is_empty() && none.shelves.is_empty());
        assert!(library(&json!({})).is_none());
    }

    #[test]
    fn reads_how_a_song_is_rated() {
        let v = json!({"playerOverlays": {"playerOverlayRenderer": {"actions": [{"likeButtonRenderer": {"target": {"videoId": "a"}, "likeStatus": "LIKE"}}]}}});
        assert_eq!((rating(&v, "a"), rating(&v, "b")), (Some(Rating::Like), None));
    }

    #[test]
    fn more_songs_join_a_list() {
        let mut page = Page { more: Some("1".into()), ..Default::default() };
        let song = json!({"musicResponsiveListItemRenderer": row(&[json!([{"text": "Title"}])])});
        let token = json!({"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "2"}}}});
        add_more(&mut page, &json!({"onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [song, token]}}]}));
        assert_eq!((page.tracks.len(), page.more.as_deref()), (1, Some("2")));
        add_more(&mut page, &json!({}));
        assert_eq!((page.tracks.len(), page.more), (1, None));
    }
}
