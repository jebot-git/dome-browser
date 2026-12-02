/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(all(target_os = "android", not(feature = "antares-embedder")))]
mod android;
#[cfg(all(target_os = "android", feature = "antares-embedder"))]
#[path = "android/antares.rs"]
mod android;
#[cfg(not(all(target_os = "android", feature = "antares-embedder")))]
pub(crate) mod app;
#[cfg(all(target_os = "android", feature = "antares-embedder"))]
#[path = "antares_app.rs"]
pub(crate) mod app;
mod host_trait;
mod log;
#[cfg(target_env = "ohos")]
mod ohos;
