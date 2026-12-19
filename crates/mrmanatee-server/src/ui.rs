//! The web front end. One set of files serves every platform: the desktop
//! program serves them on its port, and the Android and iOS apps show the
//! same files from the copy of the server that runs inside the app.

pub struct Asset {
    pub path: &'static str,
    pub content_type: &'static str,
    pub body: &'static [u8],
}

pub const ASSETS: &[Asset] = &[
    Asset {
        path: "/",
        content_type: "text/html; charset=utf-8",
        body: include_bytes!("../ui/index.html"),
    },
    Asset {
        path: "/app.js",
        content_type: "text/javascript; charset=utf-8",
        body: include_bytes!("../ui/app.js"),
    },
    Asset {
        path: "/style.css",
        content_type: "text/css; charset=utf-8",
        body: include_bytes!("../ui/style.css"),
    },
    Asset {
        path: "/player.js",
        content_type: "text/javascript; charset=utf-8",
        body: include_bytes!("../ui/player.js"),
    },
    Asset {
        path: "/providers/youtube.js",
        content_type: "text/javascript; charset=utf-8",
        body: include_bytes!("../ui/providers/youtube.js"),
    },
    Asset {
        path: "/manatee.svg",
        content_type: "image/svg+xml",
        body: include_bytes!("../ui/manatee.svg"),
    },
];

pub fn find(path: &str) -> Option<&'static Asset> {
    let path = if path == "/index.html" { "/" } else { path };
    ASSETS.iter().find(|a| a.path == path)
}
