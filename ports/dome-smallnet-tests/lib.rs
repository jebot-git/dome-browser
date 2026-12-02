// SPDX-License-Identifier: GPL-3.0-or-later
//! Test the exact shared production protocol sources without linking a UI or
//! renderer. These are the same real net/trait reexports consumed through
//! Servo's public protocol_handler API, not test replacements for that API.
extern crate self as servo;
pub use embedder_traits::EventLoopWaker;
pub mod protocol_handler {
    pub use net::fetch::methods::{Data, DoneChannel, FetchContext, fetch, is_bad_port};
    pub use net::protocols::{ProtocolHandler, ProtocolRegistry};
    pub use net_traits::http_status::HttpStatus;
    pub use net_traits::request::{Destination, Initiator, Request, RequestMode};
    pub use net_traits::response::{ProtocolRedirect, Response, ResponseBody};
    pub use net_traits::blob_url_store::UrlWithBlobClaim;
    pub use net_traits::{DiscardFetch, NetworkError, ResourceFetchTiming};
}
#[path = "../dome-fltk/src/smallnet.rs"]
mod smallnet;
#[path = "../dome-fltk/src/storage.rs"]
mod storage;
#[path = "../dome-fltk/src/identities.rs"]
mod identities;
#[cfg(test)]
#[path = "../servoshell/smallnet_bridge.rs"]
mod smallnet_bridge;
#[path = "../../components/net/content_blocker.rs"]
mod content_blocker;
