use serde::{Deserialize, Deserializer, Serialize, Serializer, de::IgnoredAny};
use std::{collections::BTreeMap, num::NonZeroU32};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub enum Window {
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "6h")]
    SixHours,
    #[default]
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
}

impl Window {
    pub(crate) fn query(self) -> &'static str {
        match self {
            Self::Hour => "1h",
            Self::SixHours => "6h",
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum NetworkFilter {
    #[default]
    All,
    Fixed,
    Mobile,
}

impl NetworkFilter {
    pub(crate) fn query(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Fixed => "fixed",
            Self::Mobile => "mobile",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct Country(String);

impl TryFrom<String> for Country {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if (2..=4).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return Ok(Self(value.to_ascii_uppercase()));
        }
        Err("invalid Radar country code")
    }
}

impl Country {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct RegionCode(String);

impl TryFrom<String> for RegionCode {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if (2..=16).contains(&value.len())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            && !value.eq_ignore_ascii_case("unknown")
        {
            return Ok(Self(value.to_ascii_uppercase()));
        }
        Err("invalid Radar region code")
    }
}

impl RegionCode {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scope {
    Summary {
        window: Window,
        country: Option<Country>,
    },
    Region {
        window: Window,
        region: RegionCode,
        asn: Option<NonZeroU32>,
        #[serde(rename = "netType")]
        net_type: NetworkFilter,
    },
    Isp {
        window: Window,
        asn: NonZeroU32,
        country: Option<Country>,
        region: Option<RegionCode>,
    },
}

impl Default for Scope {
    fn default() -> Self {
        Self::Summary {
            window: Window::default(),
            country: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Field<T> {
    #[default]
    Missing,
    Null,
    Value(T),
}

impl<T> Field<T> {
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }
}

impl<T: Serialize> Serialize for Field<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Value(value) => value.serialize(serializer),
            Self::Missing | Self::Null => serializer.serialize_none(),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Field<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::deserialize(deserializer)?.map_or(Self::Null, Self::Value))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Healthy,
    Degraded,
    Major,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Sufficiency {
    Insufficient,
    ReportedSufficient,
    Unknown,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Totals {
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub insufficient_data: Field<bool>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub status: Field<Health>,
    #[serde(flatten)]
    pub metrics: Metrics,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub p50_connect_ms: Field<f64>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub avg_upload_mbps: Field<f64>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub avg_jitter_ms: Field<f64>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub avg_speed_ratio_pct: Field<f64>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub cleanliness_delta_pp: Field<f64>,
}

impl Totals {
    pub fn sufficiency(&self) -> Sufficiency {
        match self.insufficient_data {
            Field::Value(true) => Sufficiency::Insufficient,
            Field::Value(false) => Sufficiency::ReportedSufficient,
            _ => Sufficiency::Unknown,
        }
    }

    pub fn effective_health(&self) -> Option<Health> {
        match (self.sufficiency(), &self.status) {
            (Sufficiency::ReportedSufficient, Field::Value(health)) => Some(*health),
            _ => None,
        }
    }
}

/// Percentage in the units returned by Radar (0..=100).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(try_from = "f64")]
pub struct Rate(f64);

impl Rate {
    pub fn percent(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Rate {
    type Error = &'static str;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        (0.0..=100.0)
            .contains(&value)
            .then_some(Self(value))
            .ok_or("invalid Radar percentage")
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Metrics {
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub samples: Field<u64>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub reporters: Field<u64>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub success_rate: Field<Rate>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub p50_latency_ms: Field<f64>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Family {
    pub family: String,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub status: Field<Health>,
    #[serde(flatten)]
    pub metrics: Metrics,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Profile {
    pub profile_id: String,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub transport_family: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub status: Field<Health>,
    #[serde(flatten)]
    pub metrics: Metrics,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Bucket {
    pub bucket_start: u64,
    #[serde(flatten)]
    pub metrics: Metrics,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub by_family: Field<BTreeMap<String, Metrics>>,
}

/// A block with an unconfirmed shape or aggregation scope. Only its cardinality is kept.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(from = "Vec<IgnoredAny>")]
pub struct UnverifiedRows(pub usize);

impl From<Vec<IgnoredAny>> for UnverifiedRows {
    fn from(rows: Vec<IgnoredAny>) -> Self {
        Self(rows.len())
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Analytics {
    pub window: Window,
    pub totals: Totals,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub min_reporters: Field<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub updated_at: Field<u64>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub families: Field<Vec<Family>>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub profiles: Field<Vec<Profile>>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub timeline: Field<Vec<Bucket>>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub server_outages: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub net_types: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub hourly_heatmap: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub daily_calendar: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub category_indices: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub anomalies: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub dpi_profile: Field<DpiProfile>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub locations: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub network_options: Field<NetworkOptions>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub shutdown_alert: Field<UnverifiedContent>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct DpiSymptom {
    pub symptom: String,
    pub count: u64,
    pub share_pct: Rate,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(from = "Vec<serde_json::Value>")]
pub struct DpiProfile {
    pub count: usize,
    pub rows: Vec<DpiSymptom>,
}

impl From<Vec<serde_json::Value>> for DpiProfile {
    fn from(rows: Vec<serde_json::Value>) -> Self {
        Self {
            count: rows.len(),
            rows: typed_rows(rows),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct NetworkOption {
    pub key_id: String,
    #[serde(flatten)]
    pub metrics: Metrics,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub avg_loss_pct: Field<Rate>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(from = "BTreeMap<String, serde_json::Value>")]
pub struct NetworkOptions {
    pub count: usize,
    pub groups: BTreeMap<&'static str, Vec<NetworkOption>>,
}

impl From<BTreeMap<String, serde_json::Value>> for NetworkOptions {
    fn from(mut fields: BTreeMap<String, serde_json::Value>) -> Self {
        let count = fields.len();
        let groups = ["doh", "mtu", "network_health", "dpi_check", "direct_port"]
            .into_iter()
            .filter_map(|key| match fields.remove(key) {
                Some(serde_json::Value::Array(rows)) => Some((key, typed_rows(rows))),
                _ => None,
            })
            .collect();
        Self { count, groups }
    }
}

fn typed_rows<T: serde::de::DeserializeOwned>(rows: Vec<serde_json::Value>) -> Vec<T> {
    rows.into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect()
}
#[derive(Debug, Deserialize)]
#[serde(from = "IgnoredAny")]
pub struct UnverifiedContent;

impl Serialize for UnverifiedContent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(true)
    }
}

impl From<IgnoredAny> for UnverifiedContent {
    fn from(_: IgnoredAny) -> Self {
        Self
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Summary {
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub country_code: Field<Country>,
    #[serde(flatten)]
    pub analytics: Analytics,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub regions: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub isps: Field<UnverifiedRows>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub regional_locations: Field<UnverifiedRows>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NetworkType {
    All,
    Fixed,
    Mobile,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct RegionIdentity {
    pub region_code: RegionCode,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub country_code: Field<Country>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Region {
    pub region: RegionIdentity,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub asn: Field<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub net_type: Field<NetworkType>,
    #[serde(flatten)]
    pub analytics: Analytics,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub isps: Field<UnverifiedRows>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct IspIdentity {
    pub asn: NonZeroU32,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub country_code: Field<Country>,
    #[serde(default, skip_serializing)]
    pub display_name: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub net_type_hint: Field<NetworkType>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Isp {
    pub isp: IspIdentity,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub country_code: Field<Country>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub region_code: Field<RegionCode>,
    #[serde(flatten)]
    pub analytics: Analytics,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub regions: Field<UnverifiedRows>,
}

/// Classification of the network visible to the remote server.
#[derive(Debug, Deserialize, Serialize)]
pub struct VisibleNetwork {
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub country_code: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub region_code: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub asn: Field<NonZeroU32>,
    #[serde(default, skip_serializing)]
    pub display_name: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub net_type_hint: Field<NetworkType>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub is_datacenter: Field<bool>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Data {
    Summary(Summary),
    Region(Region),
    Isp(Isp),
    VisibleNetwork(VisibleNetwork),
}

impl Data {
    pub fn analytics(&self) -> Option<&Analytics> {
        match self {
            Self::Summary(data) => Some(&data.analytics),
            Self::Region(data) => Some(&data.analytics),
            Self::Isp(data) => Some(&data.analytics),
            Self::VisibleNetwork(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Envelope<T> {
    pub(crate) status: bool,
    pub(crate) status_code: u16,
    pub(crate) data: T,
}
