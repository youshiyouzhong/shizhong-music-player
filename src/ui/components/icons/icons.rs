// Paths to icons from Tabler Icons, for use with icon.rs
// See assets/icons/LICENSE
// The filter-* icons are original works, see assets/icons/LICENSE-hummingbird-icons
//
// 图标套系切换：改下面 icon_set! 的参数
//   icon_set!("")       -> 默认套系，线宽 2
//   icon_set!("light/") -> Light 套系，线宽 1.5 + 圆角端点
// Light 套系由 res/make-icons-light.ps1 从默认套系生成，别手改 light/ 里的文件。

macro_rules! icon_set {
    ($prefix:literal) => {
        pub const ADJUSTMENTS: &str = concat!("!bundled:icons/", $prefix, "adjustments.svg");
        pub const ARROW_DOWN: &str = concat!("!bundled:icons/", $prefix, "arrow-down.svg");
        pub const ARROW_LEFT: &str = concat!("!bundled:icons/", $prefix, "arrow-left.svg");
        pub const ARROW_RIGHT: &str = concat!("!bundled:icons/", $prefix, "arrow-right.svg");
        pub const ARROW_UP: &str = concat!("!bundled:icons/", $prefix, "arrow-up.svg");
        pub const SHUFFLE: &str = concat!("!bundled:icons/", $prefix, "arrows-shuffle.svg");
        pub const CIRCLE_PLUS: &str = concat!("!bundled:icons/", $prefix, "circle-plus.svg");
        pub const FOLDER_CHECK: &str = concat!("!bundled:icons/", $prefix, "folder-check.svg");
        pub const FOLDER_SEARCH: &str = concat!("!bundled:icons/", $prefix, "folder-search.svg");
        pub const FOLDER_BOLT: &str = concat!("!bundled:icons/", $prefix, "folder-bolt.svg");
        pub const MAXIMIZE: &str = concat!("!bundled:icons/", $prefix, "maximize.svg");
        pub const MINIMIZE: &str = concat!("!bundled:icons/", $prefix, "minimize.svg");
        pub const MINUS: &str = concat!("!bundled:icons/", $prefix, "minus.svg");
        pub const PAUSE: &str = concat!("!bundled:icons/", $prefix, "player-pause.svg");
        pub const PLAY: &str = concat!("!bundled:icons/", $prefix, "player-play.svg");
        pub const NEXT_TRACK: &str = concat!("!bundled:icons/", $prefix, "player-track-next.svg");
        pub const PREV_TRACK: &str = concat!("!bundled:icons/", $prefix, "player-track-prev.svg");
        pub const PLUS: &str = concat!("!bundled:icons/", $prefix, "plus.svg");
        pub const REPEAT: &str = concat!("!bundled:icons/", $prefix, "repeat.svg");
        pub const REPEAT_ONCE: &str = concat!("!bundled:icons/", $prefix, "repeat-once.svg");
        pub const REPEAT_OFF: &str = concat!("!bundled:icons/", $prefix, "repeat-off.svg");
        pub const TRASH: &str = concat!("!bundled:icons/", $prefix, "trash.svg");
        pub const CROSS: &str = concat!("!bundled:icons/", $prefix, "x.svg");
        pub const VOLUME: &str = concat!("!bundled:icons/", $prefix, "volume.svg");
        pub const VOLUME_OFF: &str = concat!("!bundled:icons/", $prefix, "volume-off.svg");
        pub const MENU: &str = concat!("!bundled:icons/", $prefix, "menu-2.svg");
        pub const DOTS_VERTICAL: &str = concat!("!bundled:icons/", $prefix, "dots-vertical.svg");
        pub const CHEVRON_UP: &str = concat!("!bundled:icons/", $prefix, "chevron-up.svg");
        pub const CHEVRON_DOWN: &str = concat!("!bundled:icons/", $prefix, "chevron-down.svg");
        pub const CHEVRON_DOWN_THIN: &str =
            concat!("!bundled:icons/", $prefix, "chevron-down-thin.svg");
        pub const DISC: &str = concat!("!bundled:icons/", $prefix, "disc.svg");
        pub const PLAYLIST: &str = concat!("!bundled:icons/", $prefix, "playlist.svg");
        pub const PLAYLIST_ADD: &str = concat!("!bundled:icons/", $prefix, "playlist-add.svg");
        pub const PLAYLIST_REMOVE: &str = concat!("!bundled:icons/", $prefix, "playlist-x.svg");
        pub const STAR: &str = concat!("!bundled:icons/", $prefix, "star.svg");
        pub const STAR_FILLED: &str = concat!("!bundled:icons/", $prefix, "star-filled.svg");
        pub const SIDEBAR: &str = concat!("!bundled:icons/", $prefix, "layout-sidebar.svg");
        pub const SIDEBAR_INACTIVE: &str =
            concat!("!bundled:icons/", $prefix, "layout-sidebar-inactive.svg");
        pub const SEARCH: &str = concat!("!bundled:icons/", $prefix, "search.svg");
        pub const CHECK: &str = concat!("!bundled:icons/", $prefix, "check.svg");
        pub const LOCK: &str = concat!("!bundled:icons/", $prefix, "lock.svg");
        pub const BOOKS: &str = concat!("!bundled:icons/", $prefix, "books.svg");
        pub const ALERT_CIRCLE: &str = concat!("!bundled:icons/", $prefix, "alert-circle.svg");
        pub const WORLD: &str = concat!("!bundled:icons/", $prefix, "world.svg");
        pub const WORLD_CHECK: &str = concat!("!bundled:icons/", $prefix, "world-check.svg");
        pub const WORLD_X: &str = concat!("!bundled:icons/", $prefix, "world-x.svg");
        pub const GRID: &str = concat!("!bundled:icons/", $prefix, "layout-grid.svg");
        pub const GRID_INACTIVE: &str =
            concat!("!bundled:icons/", $prefix, "layout-grid-inactive.svg");
        pub const LIST: &str = concat!("!bundled:icons/", $prefix, "layout-list.svg");
        pub const LIST_INACTIVE: &str =
            concat!("!bundled:icons/", $prefix, "layout-list-inactive.svg");
        pub const USERS: &str = concat!("!bundled:icons/", $prefix, "users.svg");
        pub const SORT_DESCENDING: &str = concat!("!bundled:icons/", $prefix, "sort-descending.svg");
        pub const SORT_ASCENDING: &str = concat!("!bundled:icons/", $prefix, "sort-ascending.svg");
        pub const REPEAT_SEQ: &str = concat!("!bundled:icons/", $prefix, "repeat-seq.svg");
        pub const REPEAT_ONE_MARK: &str =
            concat!("!bundled:icons/", $prefix, "repeat-one-mark.svg");
        pub const FOLDER_X: &str = concat!("!bundled:icons/", $prefix, "folder-x.svg");
        pub const MICROPHONE: &str = concat!("!bundled:icons/", $prefix, "microphone-2.svg");
        pub const PENCIL: &str = concat!("!bundled:icons/", $prefix, "pencil.svg");
        #[cfg(feature = "update")]
        pub const UPDATE: &str = concat!("!bundled:icons/", $prefix, "arrow-big-down-lines.svg");
        pub const FILE_EXPORT: &str = concat!("!bundled:icons/", $prefix, "file-export.svg");
        pub const MUSIC: &str = concat!("!bundled:icons/", $prefix, "music.svg");
        pub const POWER: &str = concat!("!bundled:icons/", $prefix, "power.svg");
        pub const FOLDER: &str = concat!("!bundled:icons/", $prefix, "folder.svg");
        pub const FOLDER_OPEN: &str = concat!("!bundled:icons/", $prefix, "folder-open.svg");
        pub const FILE: &str = concat!("!bundled:icons/", $prefix, "file.svg");
        pub const CHEVRON_RIGHT: &str = concat!("!bundled:icons/", $prefix, "chevron-right.svg");
        pub const REFRESH: &str = concat!("!bundled:icons/", $prefix, "refresh.svg");
        pub const FILTER_BELL: &str = concat!("!bundled:icons/", $prefix, "filter-bell.svg");
        pub const FILTER_LOW_PASS: &str = concat!("!bundled:icons/", $prefix, "filter-low-pass.svg");
        pub const FILTER_HIGH_PASS: &str =
            concat!("!bundled:icons/", $prefix, "filter-high-pass.svg");
        pub const FILTER_BAND_PASS: &str =
            concat!("!bundled:icons/", $prefix, "filter-band-pass.svg");
        pub const FILTER_NOTCH: &str = concat!("!bundled:icons/", $prefix, "filter-notch.svg");
        pub const ACCESS_POINT: &str = concat!("!bundled:icons/", $prefix, "access-point.svg");
        pub const SELECTOR: &str = concat!("!bundled:icons/", $prefix, "selector.svg");
        pub const FILTER: &str = concat!("!bundled:icons/", $prefix, "filter.svg");
        pub const FILTER_INACTIVE: &str =
            concat!("!bundled:icons/", $prefix, "filter-inactive.svg");
    };
}

icon_set!("light/");

/// 应用图标走图片，不受 SVG 蒙版上色影响
pub const APP_ICON: &str = "!bundled:images/app-icon.png";