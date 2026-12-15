use crate::{
    DwellError,
    store::{Store, meta},
    web,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Filters {
    pub domains: Vec<String>,
    pub set_at_ms: i64,
    pub set_by: String,
}

impl Filters {
    pub fn load(store: &Store) -> Result<Self, DwellError> {
        Ok(Self::parse(store.meta(meta::SITE_FILTERS)?))
    }

    pub fn parse(value: Option<String>) -> Self {
        value
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }

    pub fn hides(&self, domain: &str) -> bool {
        self.domains.iter().any(|filter| {
            domain == filter
                || (!filter.starts_with('[')
                    && filter.parse::<std::net::IpAddr>().is_err()
                    && domain
                        .strip_suffix(filter)
                        .is_some_and(|prefix| prefix.ends_with('.')))
        })
    }

    pub fn admit(&self, domain: Option<String>) -> Option<String> {
        domain.filter(|d| !self.hides(d))
    }

    pub fn normalize(site: &str) -> Result<String, DwellError> {
        web::normalize_domain(site).ok_or_else(|| {
            DwellError::InvalidArgument("Enter a website domain, such as example.com.".into())
        })
    }

    pub fn serialize(&self) -> String {
        serde_json::to_string(self).expect("site filters serialize")
    }
}
