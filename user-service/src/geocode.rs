use anyhow::Error;
use async_nats::service::Request;
use common::{
    message::location::{
        GeocodeForwardRequest, GeocodeForwardResponse, GeocodeRequest, GeocodeResolveRequest,
        GeocodeResolveResponse, GeocodeResponse, GeocodeResult, GeocodeReverseRequest,
        GeocodeReverseResponse,
    },
    service::decode_structured_message,
    shared::db,
    timestring::TimeString,
};

#[derive(serde::Deserialize)]
struct OpenCageResult {
    formatted: String,
    geometry: OpenCageGeometry,
    #[serde(default)]
    components: OpenCageComponents,
}

#[derive(serde::Deserialize)]
struct OpenCageGeometry {
    lat: f64,
    lng: f64,
}

/// The address components OpenCage returns per result. The city-like level
/// arrives under whichever key fits the place (city / town / village /
/// hamlet); `city_level()` collapses them.
#[derive(serde::Deserialize, Default)]
struct OpenCageComponents {
    #[serde(default)]
    road: String,
    #[serde(default)]
    house_number: String,
    #[serde(default)]
    postcode: String,
    #[serde(default)]
    city: String,
    #[serde(default)]
    town: String,
    #[serde(default)]
    village: String,
    #[serde(default)]
    hamlet: String,
    #[serde(default)]
    state: String,
    /// The state's code within its country (`AZ`), where OpenCage knows it.
    #[serde(default)]
    state_code: String,
    #[serde(default)]
    country: String,
    #[serde(default)]
    country_code: String,
}

impl OpenCageComponents {
    fn city_level(&self) -> String {
        [&self.city, &self.town, &self.village, &self.hamlet]
            .into_iter()
            .find(|c| !c.is_empty())
            .cloned()
            .unwrap_or_default()
    }
}

#[derive(serde::Deserialize)]
struct OpenCageResponse {
    results: Vec<OpenCageResult>,
}

pub async fn geocode(req: &Request) -> Result<GeocodeResponse, Error> {
    let message: GeocodeRequest = decode_structured_message(req.message.clone())?;

    let normalized = message.query.trim().to_lowercase();
    if normalized.len() < 3 {
        return Ok(GeocodeResponse {
            results: Vec::new(),
        });
    }

    // Check cache first
    let cached = sqlx::query!(
        r#"SELECT id, formatted
           FROM geocode_cache
           WHERE query = ?
           LIMIT 5"#,
        normalized
    )
    .fetch_all(db())
    .await?;

    if !cached.is_empty() {
        let results = cached
            .into_iter()
            .map(|row| GeocodeResult {
                id: row.id,
                formatted: row.formatted,
            })
            .collect();
        return Ok(GeocodeResponse { results });
    }

    // Call OpenCageData API
    let api_key = env!("OPENCAGEDATA_KEY");
    let client = reqwest::Client::new();
    let response = client
        .get("https://api.opencagedata.com/geocode/v1/json")
        .query(&[
            ("q", normalized.as_str()),
            ("key", api_key),
            ("limit", "5"),
            ("no_annotations", "1"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json::<OpenCageResponse>()
        .await?;

    let now = TimeString::now().to_string();
    let mut results = Vec::new();

    for ocr in response.results {
        let id = ulid::Ulid::new().to_string();

        sqlx::query!(
            r#"INSERT INTO geocode_cache (id, query, formatted, latitude, longitude, created_at)
               VALUES (?, ?, ?, ?, ?, ?)
               ON CONFLICT (query, formatted) DO NOTHING"#,
            id,
            normalized,
            ocr.formatted,
            ocr.geometry.lat,
            ocr.geometry.lng,
            now
        )
        .execute(db())
        .await?;

        // Read the actual id (handles both insert and conflict cases)
        let actual_id = sqlx::query_scalar!(
            r#"SELECT id FROM geocode_cache WHERE query = ? AND formatted = ?"#,
            normalized,
            ocr.formatted
        )
        .fetch_one(db())
        .await?;

        results.push(GeocodeResult {
            id: actual_id,
            formatted: ocr.formatted,
        });
    }

    Ok(GeocodeResponse { results })
}

pub async fn resolve(req: &Request) -> Result<GeocodeResolveResponse, Error> {
    let message: GeocodeResolveRequest = decode_structured_message(req.message.clone())?;

    let row = sqlx::query!(
        r#"SELECT formatted, latitude, longitude
           FROM geocode_cache
           WHERE id = ?"#,
        message.id
    )
    .fetch_one(db())
    .await?;

    Ok(GeocodeResolveResponse {
        formatted: row.formatted,
        latitude: row.latitude,
        longitude: row.longitude,
    })
}

/// `user.geocode.reverse` — resolve coordinates to address components via
/// OpenCage, cached in `geocode_reverse_cache`. A point with no result caches
/// (and returns) empty components — that's a real answer (open ocean), not an
/// error.
pub async fn reverse(req: &Request) -> Result<GeocodeReverseResponse, Error> {
    let message: GeocodeReverseRequest = decode_structured_message(req.message.clone())?;

    reverse_lookup(message.latitude, message.longitude).await
}

/// The body of `reverse`, callable without a NATS request in hand.
///
/// Split out so that work inside this service -- naming the state an account
/// sits in, for one -- can reuse the same lookup and the same cache rather than
/// asking itself over the network.
pub async fn reverse_lookup(
    latitude: f64,
    longitude: f64,
) -> Result<GeocodeReverseResponse, Error> {
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        anyhow::bail!("Coordinates out of range");
    }

    // Round to 5 decimal places (~1 m) so nearby lookups share a cache entry.
    let latitude = (latitude * 1e5).round() / 1e5;
    let longitude = (longitude * 1e5).round() / 1e5;

    let cached = sqlx::query!(
        r#"SELECT formatted, road, house_number, city, state, postcode, country, country_code
           FROM geocode_reverse_cache
           WHERE latitude = ? AND longitude = ?"#,
        latitude,
        longitude
    )
    .fetch_optional(db())
    .await?;

    if let Some(row) = cached {
        return Ok(GeocodeReverseResponse {
            formatted: row.formatted,
            road: row.road,
            house_number: row.house_number,
            city: row.city,
            state: row.state,
            postcode: row.postcode,
            country: row.country,
            country_code: row.country_code,
        });
    }

    let api_key = env!("OPENCAGEDATA_KEY");
    let query = format!("{latitude},{longitude}");
    let response = reqwest::Client::new()
        .get("https://api.opencagedata.com/geocode/v1/json")
        .query(&[
            ("q", query.as_str()),
            ("key", api_key),
            ("limit", "1"),
            ("no_annotations", "1"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json::<OpenCageResponse>()
        .await?;

    let result = response
        .results
        .into_iter()
        .next()
        .map(|r| GeocodeReverseResponse {
            formatted: r.formatted,
            city: r.components.city_level(),
            road: r.components.road,
            house_number: r.components.house_number,
            state: r.components.state,
            postcode: r.components.postcode,
            country: r.components.country,
            country_code: r.components.country_code,
        })
        .unwrap_or_default();

    let id = ulid::Ulid::new().to_string();
    let now = TimeString::now().to_string();
    sqlx::query!(
        r#"INSERT INTO geocode_reverse_cache
               (id, latitude, longitude, formatted, road, house_number,
                city, state, postcode, country, country_code, created_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (latitude, longitude) DO NOTHING"#,
        id,
        latitude,
        longitude,
        result.formatted,
        result.road,
        result.house_number,
        result.city,
        result.state,
        result.postcode,
        result.country,
        result.country_code,
        now
    )
    .execute(db())
    .await?;

    Ok(result)
}

/// `user.geocode.forward`: where OpenCage finds the place a query names
/// first, searching only the country `within` names, if any. A place found
/// outside the state `within` names, if any, is no answer, as no place found
/// at all is none: the caller then looks again with less to go on. A result
/// that names no state isn't held to one.
pub async fn forward(req: &Request) -> Result<GeocodeForwardResponse, Error> {
    let message: GeocodeForwardRequest = decode_structured_message(req.message.clone())?;

    let query = message.query.trim().to_lowercase();
    if query.len() < 3 {
        anyhow::bail!("Query too short");
    }
    let country = message
        .within
        .as_ref()
        .map(|within| within.country.trim().to_lowercase())
        .unwrap_or_default();

    let found = match sqlx::query_as!(
        Found,
        r#"SELECT latitude, longitude, state_code
           FROM geocode_forward_cache
           WHERE query = ? AND country = ?"#,
        query,
        country
    )
    .fetch_optional(db())
    .await?
    {
        Some(found) => found,
        None => look_up(&query, &country).await?,
    };

    if let Some(state) = message
        .within
        .as_ref()
        .and_then(|within| within.state.as_deref())
        && !found.state_code.is_empty()
        && !found.state_code.eq_ignore_ascii_case(state.trim())
    {
        anyhow::bail!("Found in {}, not {state}", found.state_code);
    }

    Ok(GeocodeForwardResponse {
        latitude: found.latitude,
        longitude: found.longitude,
    })
}

/// Where a forward geocode found its place.
struct Found {
    latitude: f64,
    longitude: f64,
    /// The code of the state the place is in, or empty when OpenCage named
    /// none.
    state_code: String,
}

/// Ask OpenCage where `query` is, in `country` (a code) or, empty, anywhere,
/// and keep what it says.
async fn look_up(query: &str, country: &str) -> Result<Found, Error> {
    let api_key = env!("OPENCAGEDATA_KEY");
    let mut params = vec![
        ("q", query),
        ("key", api_key),
        ("limit", "1"),
        ("no_annotations", "1"),
    ];
    if !country.is_empty() {
        params.push(("countrycode", country));
    }
    let response = reqwest::Client::new()
        .get("https://api.opencagedata.com/geocode/v1/json")
        .query(&params)
        .send()
        .await?
        .error_for_status()?
        .json::<OpenCageResponse>()
        .await?;

    let result = response
        .results
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("No geocode results"))?;

    let now = TimeString::now().to_string();
    sqlx::query!(
        r#"INSERT INTO geocode_forward_cache
               (query, country, formatted, latitude, longitude, state_code, created_at)
           VALUES (?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (query, country) DO NOTHING"#,
        query,
        country,
        result.formatted,
        result.geometry.lat,
        result.geometry.lng,
        result.components.state_code,
        now
    )
    .execute(db())
    .await?;

    Ok(Found {
        latitude: result.geometry.lat,
        longitude: result.geometry.lng,
        state_code: result.components.state_code,
    })
}
