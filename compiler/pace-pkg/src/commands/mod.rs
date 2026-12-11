mod auth;
mod deps;
mod outdated;
mod publish;
mod registry;

pub use auth::*;
pub use deps::*;
pub use outdated::*;
pub use publish::*;
pub use registry::*;

pub(crate) fn registry_base_url() -> String {
    let url = std::env::var("PACE_REGISTRY_URL")
        .unwrap_or_else(|_| "https://pace-registry.pace-lang.workers.dev/api/packages".to_string());
    let trimmed = url.trim_end_matches('/');
    trimmed
        .strip_suffix("/api/packages")
        .unwrap_or(trimmed)
        .to_string()
}
