//! Market data download.
//!
//! * Price history by ISIN: Financial Times Markets Data
//!   (search by ISIN -> `xid` -> full daily series).
//!   Fallback for ETFs: justETF.
//! * Spanish pension plans by DGS code (e.g. `N5138`): comparadorfondos.com
//!   (daily net asset value since the plan's inception).
//! * Macro data/forecasts: ECB Data Portal (European Central Bank):
//!   key interest rates, Survey of Professional Forecasters and the staff
//!   macroeconomic projections; US Federal Reserve target range and FOMC
//!   Summary of Economic Projections via FRED (St. Louis Fed).
//! * Fund factsheets: Financial Times (key facts and Morningstar risk measures),
//!   comparadorfondos.com for Spanish pension plans.

use anyhow::{Context, Result, anyhow, bail};
use chrono::NaiveDate;
use serde_json::Value;
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct SecurityInfo {
    pub isin: String,
    pub name: String,
    pub currency: String,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct History {
    pub info: SecurityInfo,
    /// (date, close) sorted in ascending order
    pub prices: Vec<(NaiveDate, f64)>,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent(UA)
        .build()
        .into()
}

fn get_text(url: &str) -> Result<String> {
    let mut resp = agent()
        .get(url)
        .header("Accept", "application/json, text/plain, */*")
        .call()
        .with_context(|| format!("GET {url}"))?;
    Ok(resp.body_mut().with_config().limit(50_000_000).read_to_string()?)
}

pub fn is_valid_isin(isin: &str) -> bool {
    let s = isin.trim().to_uppercase();
    if s.len() != 12 || !s[..2].chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    if !s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    // Check digit (Luhn over the letters-to-digits expansion)
    let mut digits = String::new();
    for c in s[..11].chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            digits.push_str(&((c as u32 - 'A' as u32) + 10).to_string());
        }
    }
    let mut sum = 0;
    for (i, ch) in digits.chars().rev().enumerate() {
        let mut d = ch.to_digit(10).unwrap();
        if i % 2 == 0 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
    }
    let check = (10 - (sum % 10)) % 10;
    s.chars().last().and_then(|c| c.to_digit(10)) == Some(check)
}

/// Normalises an identifier: letters and digits only, uppercase
/// (accepts "IE00 B4L5 Y983", "ie00b4l5y983", "0P0001CLDJ"...).
pub fn normalize_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase()
}

/// DGS code of the Spanish Directorate-General for Insurance and Pension Funds:
/// `N` (plan) or `F` (fund) followed by up to 4 digits. Returns the canonical
/// 4-digit form (`n21` -> `N0021`, `N-5138` -> `N5138`).
pub fn dgs_code(s: &str) -> Option<String> {
    let id = normalize_id(s);
    let mut ch = id.chars();
    let first = ch.next()?;
    let digits: String = ch.collect();
    if !matches!(first, 'N' | 'F') || digits.is_empty() || digits.len() > 4 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("{first}{:0>4}", digits))
}

pub fn is_dgs(s: &str) -> bool {
    dgs_code(s).is_some()
}

/// Identifier usable without a lookup: ISIN with a valid check digit, or a DGS code.
pub fn is_valid_id(s: &str) -> bool {
    let id = normalize_id(s);
    (looks_like_isin(&id) && is_valid_isin(&id)) || is_dgs(&id)
}

/// Does it look like an ISIN? (12 characters, the first two letters)
pub fn looks_like_isin(s: &str) -> bool {
    s.len() == 12 && s[..2].chars().all(|c| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Converts any identifier (ISIN, Morningstar code `0P...`, ticker) into the
/// security's ISIN using the Financial Times search.
/// Returns (isin, name).
pub fn resolve_isin(id: &str) -> Result<(String, String)> {
    let id = normalize_id(id);
    if id.is_empty() {
        bail!(t!("empty identifier", "identificador vacío"));
    }
    if let Some(code) = dgs_code(&id) {
        return Ok((code, String::new()));
    }
    let url = format!("https://markets.ft.com/data/searchapi/searchsecurities?query={id}");
    let v: Value = serde_json::from_str(&get_text(&url)?)?;
    let list = v["data"]["security"].as_array().cloned().unwrap_or_default();
    let isin_of = |s: &Value| -> Option<String> {
        let sym = s["symbol"].as_str()?;
        let first = sym.split(':').next()?.to_uppercase();
        looks_like_isin(&first).then_some(first)
    };
    let pick = list
        .iter()
        .filter(|s| isin_of(s).is_some())
        .max_by_key(|s| {
            (
                s["symbol"].as_str().is_some_and(|x| x.ends_with(":EUR")),
                s["isPrimary"].as_bool() == Some(true),
            )
        });
    match pick {
        Some(s) => Ok((isin_of(s).unwrap(), s["name"].as_str().unwrap_or("").to_string())),
        None if looks_like_isin(&id) => Ok((id.clone(), String::new())),
        None => bail!(tf!("no fund found for identifier “{id}”", "no se ha encontrado ningún fondo con el identificador «{id}»")),
    }
}

/// Downloads the full history of an ISIN (FT; justETF if that fails)
/// or of a pension plan by its DGS code.
pub fn fetch_history(isin: &str) -> Result<History> {
    if let Some(code) = dgs_code(isin) {
        return fetch_dgs(&code);
    }
    let mut isin = normalize_id(isin);
    // Morningstar code, ticker or ISIN with a wrong check digit: look up its ISIN
    if !(looks_like_isin(&isin) && is_valid_isin(&isin)) {
        if let Ok((found, _)) = resolve_isin(&isin) {
            isin = found;
        }
    }
    match fetch_ft(&isin) {
        Ok(h) if !h.prices.is_empty() => Ok(h),
        ft_err => match fetch_justetf(&isin) {
            Ok(h) if !h.prices.is_empty() => Ok(h),
            je => {
                let no_data = || t!("no data", "sin datos").to_string();
                let e1 = ft_err.err().map(|e| e.to_string()).unwrap_or_else(no_data);
                let e2 = je.err().map(|e| e.to_string()).unwrap_or_else(no_data);
                bail!(tf!("No data found for {isin}. FT: {e1}; justETF: {e2}", "No hay datos para {isin}. FT: {e1}; justETF: {e2}"))
            }
        },
    }
}

/// Pension plan by DGS code. The public comparadorfondos.com page embeds the
/// full daily net asset value series in its initial payload.
fn fetch_dgs(code: &str) -> Result<History> {
    let url = format!("https://comparadorfondos.com/plans/{code}");
    let mut resp = agent()
        .get(&url)
        .header("Accept", "text/html,application/xhtml+xml")
        .call()
        .with_context(|| format!("GET {url}"))?;
    let html = resp.body_mut().with_config().limit(50_000_000).read_to_string()?;
    let prices = parse_dgs_prices(&html);
    if prices.is_empty() {
        bail!(tf!("no net asset values for plan {code}", "no hay valores liquidativos del plan {code}"));
    }
    let name = parse_dgs_field(&html, code, "name").unwrap_or_else(|| code.to_string());
    let currency = json_unescaped(&html)
        .split("\"currency\":\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .unwrap_or("EUR")
        .to_string();
    Ok(History {
        info: SecurityInfo { isin: code.to_string(), name, currency, source: "comparadorfondos.com (DGS)".into() },
        prices,
    })
}

/// The HTML carries the JSON escaped inside strings (`\"date\":...`).
fn json_unescaped(html: &str) -> String {
    html.replace("\\\"", "\"")
}

fn parse_dgs_prices(html: &str) -> Vec<(NaiveDate, f64)> {
    let s = json_unescaped(html);
    let mut out: std::collections::BTreeMap<NaiveDate, f64> = Default::default();
    for chunk in s.split("{\"date\":\"").skip(1) {
        let Some(date) = chunk.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
            continue;
        };
        let head = &chunk[..chunk.len().min(200)];
        if !head.contains("\"performance_type\":\"DAILY\"") {
            continue;
        }
        let Some(v) = head
            .split("\"performance\":")
            .nth(1)
            .and_then(|r| r.split(|c| c == ',' || c == '}').next())
            .and_then(|n| n.trim().parse::<f64>().ok())
        else {
            continue;
        };
        if v > 0.0 {
            out.insert(date, v);
        }
    }
    out.into_iter().collect()
}

/// Looks for `"field":"value","identifier":"<code>"` in the page data.
fn parse_dgs_field(html: &str, code: &str, field: &str) -> Option<String> {
    let s = json_unescaped(html);
    let marker = format!("\",\"identifier\":\"{code}\"");
    let idx = s.find(&marker)?;
    let before = &s[..idx];
    let key = format!("\"{field}\":\"");
    let start = before.rfind(&key)? + key.len();
    let v = before[start..].trim();
    (!v.is_empty() && v.len() < 200).then(|| v.replace("\\u0026", "&"))
}

fn fetch_ft(isin: &str) -> Result<History> {
    let url = format!("https://markets.ft.com/data/searchapi/searchsecurities?query={isin}");
    let v: Value = serde_json::from_str(&get_text(&url)?)?;
    let list = v["data"]["security"]
        .as_array()
        .ok_or_else(|| anyhow!("unexpected search response"))?;
    if list.is_empty() {
        bail!(t!("ISIN not found", "ISIN no encontrado"));
    }
    // Prefer the EUR listing; then the primary one.
    let pick = list
        .iter()
        .find(|s| s["symbol"].as_str().is_some_and(|x| x.ends_with(":EUR")))
        .or_else(|| list.iter().find(|s| s["isPrimary"].as_bool() == Some(true)))
        .unwrap_or(&list[0]);
    let xid = pick["xid"].as_str().ok_or_else(|| anyhow!("no xid"))?.to_string();
    let name = pick["name"].as_str().unwrap_or(isin).to_string();
    let symbol = pick["symbol"].as_str().unwrap_or("").to_string();

    let body = serde_json::json!({
        "days": 20000,
        "dataNormalized": false,
        "dataPeriod": "Day",
        "dataInterval": 1,
        "realtime": false,
        "yFormat": "0.###",
        "timeServiceFormat": "JSON",
        "returnDateType": "ISO8601",
        "elements": [{"Type": "price", "Symbol": xid}]
    });
    let mut resp = agent()
        .post("https://markets.ft.com/data/chartapi/series")
        .content_type("application/json")
        .send(body.to_string())
        .context("POST FT chartapi")?;
    let text = resp.body_mut().with_config().limit(50_000_000).read_to_string()?;
    let v: Value = serde_json::from_str(&text)?;
    let dates = v["Dates"].as_array().ok_or_else(|| anyhow!("no dates"))?;
    let el = &v["Elements"][0];
    let currency = el["Currency"].as_str().unwrap_or("").to_string();
    let closes = el["ComponentSeries"]
        .as_array()
        .and_then(|c| c.iter().find(|s| s["Type"] == "Close"))
        .and_then(|s| s["Values"].as_array())
        .ok_or_else(|| anyhow!("no closes"))?;
    let mut prices = Vec::with_capacity(dates.len());
    for (d, c) in dates.iter().zip(closes.iter()) {
        if let (Some(d), Some(c)) = (d.as_str(), c.as_f64()) {
            if let Ok(date) = NaiveDate::parse_from_str(&d[..10.min(d.len())], "%Y-%m-%d") {
                if c > 0.0 {
                    prices.push((date, c));
                }
            }
        }
    }
    prices.sort_by_key(|p| p.0);
    prices.dedup_by_key(|p| p.0);
    Ok(History {
        info: SecurityInfo {
            isin: isin.to_string(),
            name,
            currency,
            source: format!("Financial Times ({symbol})"),
        },
        prices,
    })
}

fn fetch_justetf(isin: &str) -> Result<History> {
    let url = format!(
        "https://www.justetf.com/api/etfs/{isin}/performance-chart?locale=es&currency=EUR&valuesType=MARKET_VALUE&reduceData=false&includeDividends=false"
    );
    let v: Value = serde_json::from_str(&get_text(&url)?)?;
    let series = v["series"].as_array().ok_or_else(|| anyhow!("no series"))?;
    let mut prices = Vec::with_capacity(series.len());
    let mut last = f64::NAN;
    for p in series {
        let (Some(d), Some(val)) = (p["date"].as_str(), p["value"]["raw"].as_f64()) else {
            continue;
        };
        let Ok(date) = NaiveDate::parse_from_str(d, "%Y-%m-%d") else {
            continue;
        };
        // justETF fills weekends with the previous value: drop them
        use chrono::Datelike;
        if matches!(date.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) && val == last {
            continue;
        }
        last = val;
        prices.push((date, val));
    }
    Ok(History {
        info: SecurityInfo {
            isin: isin.to_string(),
            name: isin.to_string(),
            currency: "EUR".into(),
            source: "justETF".into(),
        },
        prices,
    })
}

/// Official ECB data used for the forecast.
#[derive(Debug, Clone, Default)]
pub struct EcbData {
    /// Deposit facility rate (%), and date
    pub deposit_rate: Option<(String, f64)>,
    /// SPF: expected long-term HICP inflation (%), round
    pub inflation_lt: Option<(String, f64)>,
    /// SPF: expected long-term real GDP growth (%), round
    pub gdp_lt: Option<(String, f64)>,
    /// SPF: expected inflation for next year (%), round
    pub inflation_1y: Option<(String, f64)>,
}

fn ecb_last(key: &str) -> Result<(String, f64)> {
    let url = format!(
        "https://data-api.ecb.europa.eu/service/data/{key}?format=csvdata&lastNObservations=1"
    );
    let text = get_text(&url)?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().ok_or_else(|| anyhow!("empty csv"))?.split(',').collect();
    let ti = header.iter().position(|h| *h == "TIME_PERIOD").ok_or_else(|| anyhow!("csv"))?;
    let vi = header.iter().position(|h| *h == "OBS_VALUE").ok_or_else(|| anyhow!("csv"))?;
    let mut best: Option<(String, f64)> = None;
    for line in lines {
        let cols: Vec<&str> = line.split(',').collect();
        if let (Some(t), Some(v)) = (cols.get(ti), cols.get(vi)) {
            if let Ok(v) = v.parse::<f64>() {
                if best.as_ref().is_none_or(|b| t.to_string() > b.0) {
                    best = Some((t.to_string(), v));
                }
            }
        }
    }
    best.ok_or_else(|| anyhow!("no observations"))
}

pub fn fetch_ecb() -> EcbData {
    use chrono::Datelike;
    let next_year = chrono::Local::now().year() + 1;
    EcbData {
        deposit_rate: ecb_last("FM/D.U2.EUR.4F.KR.DFR.LEV").ok(),
        inflation_lt: ecb_last("SPF/Q.U2.HICP.POINT.LT.Q.AVG").ok(),
        gdp_lt: ecb_last("SPF/Q.U2.RGDP.POINT.LT.Q.AVG").ok(),
        inflation_1y: ecb_last(&format!("SPF/Q.U2.HICP.POINT.{next_year}.Q.AVG"))
            .ok()
            .map(|(r, v)| (format!("{next_year} (round {r})"), v)),
    }
}

// ------------------------------------------------------------ fund factsheets

/// Descriptive data and third-party risk ratios of a fund, ETF or pension plan.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FundInfo {
    pub id: String,
    pub name: String,
    /// Where the data comes from (e.g. "Financial Times (IE00B4L5Y983:EUR)")
    pub source: String,
    /// Key facts as (label, value): fund type, category, launch date, domicile, fund size,
    /// ongoing charge, manager, depositary...
    pub facts: Vec<(String, String)>,
    /// Risk measures published by the source (Morningstar via FT), one row per period.
    pub risk: Vec<RiskMeasures>,
    /// Benchmark used for alpha/beta/R²
    pub benchmark: Option<String>,
    /// "As of" date of the risk measures, as published
    pub risk_as_of: Option<String>,
    /// Ongoing charge / management fee in % per year, if published
    pub ongoing_charge_pct: Option<f64>,
    /// Date the data was downloaded (YYYY-MM-DD)
    pub fetched: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RiskMeasures {
    /// "1 year", "3 years", "5 years"
    pub period: String,
    pub alpha: Option<f64>,
    pub beta: Option<f64>,
    pub information_ratio: Option<f64>,
    pub r_squared: Option<f64>,
    pub sharpe: Option<f64>,
    /// Annualised standard deviation in %
    pub std_dev: Option<f64>,
}

/// Downloads the factsheet of a security: Financial Times for ISINs (summary + risk pages),
/// comparadorfondos.com for Spanish pension plans (DGS code).
pub fn fetch_fund_info(id: &str) -> Result<FundInfo> {
    let fetched = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
    if let Some(code) = dgs_code(id) {
        let mut f = fetch_dgs_info(&code)?;
        f.fetched = fetched;
        return Ok(f);
    }
    let mut f = fetch_ft_info(&normalize_id(id))?;
    f.fetched = fetched;
    Ok(f)
}

fn html_text(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&nbsp;", " ")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `<th>label</th><td>value</td>` pairs of an HTML page.
fn th_td_pairs(html: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for chunk in html.split("<th").skip(1) {
        let Some(th_end) = chunk.find("</th>") else { continue };
        let th = &chunk[..th_end];
        let th = th.find('>').map(|i| &th[i + 1..]).unwrap_or(th);
        let rest = chunk[th_end + 5..].trim_start();
        if !rest.starts_with("<td") {
            continue;
        }
        let Some(td_end) = rest.find("</td>") else { continue };
        let td = &rest[..td_end];
        let td = td.find('>').map(|i| &td[i + 1..]).unwrap_or(td);
        let (k, v) = (html_text(th), html_text(td));
        if !k.is_empty() && !v.is_empty() && v != "--" && k.len() < 60 {
            out.push((k, v));
        }
    }
    out
}

fn parse_signed(s: &str) -> Option<f64> {
    let t = s.trim().trim_end_matches('%').replace(',', "");
    if t == "--" || t.is_empty() {
        return None;
    }
    t.trim_start_matches('+').parse().ok()
}

fn fetch_ft_info(isin: &str) -> Result<FundInfo> {
    let url = format!("https://markets.ft.com/data/searchapi/searchsecurities?query={isin}");
    let v: Value = serde_json::from_str(&get_text(&url)?)?;
    let list = v["data"]["security"].as_array().ok_or_else(|| anyhow!("unexpected search response"))?;
    let pick = list
        .iter()
        .find(|s| s["symbol"].as_str().is_some_and(|x| x.ends_with(":EUR")))
        .or_else(|| list.iter().find(|s| s["isPrimary"].as_bool() == Some(true)))
        .or(list.first())
        .ok_or_else(|| anyhow!("ISIN not found"))?;
    let symbol = pick["symbol"].as_str().unwrap_or(isin).to_string();
    let name = pick["name"].as_str().unwrap_or(isin).to_string();
    let path = pick["url"].as_str().unwrap_or("").trim_start_matches('~').to_string();
    let summary_url = if path.contains("tearsheet") {
        format!("https://markets.ft.com/data{path}")
    } else {
        format!("https://markets.ft.com/data/funds/tearsheet/summary?s={symbol}")
    };
    let html = get_text(&summary_url)?;
    let wanted = [
        "Fund type",
        "Investment style (stocks)",
        "Income treatment",
        "Morningstar category",
        "Launch date",
        "Domicile",
        "Manager & start date",
        "Pricing frequency",
        "Fund size",
        "Share class size",
        "Ongoing charge",
        "Max annual charge",
        "Initial charge",
        "Exit charge",
        "Min. initial investment",
        "Base currency",
        "Asset class",
        "Category",
        "Benchmark",
        "Replication method",
        "Total expense ratio",
        "Net assets",
        "Exchange",
    ];
    let mut facts = vec![];
    for (k, v) in th_td_pairs(&html) {
        if wanted.contains(&k.as_str()) && !facts.iter().any(|(a, _): &(String, String)| a == &k) {
            facts.push((k, v));
        }
    }
    let ongoing_charge_pct = facts
        .iter()
        .find(|(k, _)| k == "Ongoing charge" || k == "Total expense ratio")
        .and_then(|(_, v)| parse_signed(v));

    // risk measures (Morningstar, published by FT)
    let mut risk = vec![];
    let (mut benchmark, mut risk_as_of) = (None, None);
    if let Ok(rhtml) = get_text(&summary_url.replace("/summary?", "/risk?")) {
        for (panel, label) in [("modriskmeasures1y-panel", "1 year"), ("modriskmeasures3y-panel", "3 years"), ("modriskmeasures5y-panel", "5 years")] {
            let Some(i) = rhtml.find(&format!("id=\"{panel}\"")) else { continue };
            let seg = &rhtml[i..];
            let seg = &seg[..seg.len().min(6000)];
            let seg = seg.find("mod-ui-tab__panel").filter(|j| *j > 10).map(|j| &seg[..j]).unwrap_or(seg);
            let text = html_text(seg);
            let grab = |key: &str| -> Option<f64> {
                let rest = text.split(key).nth(1)?;
                rest.split_whitespace().next().and_then(parse_signed)
            };
            let m = RiskMeasures {
                period: label.into(),
                alpha: grab("Alpha "),
                beta: grab("Beta "),
                information_ratio: grab("Information ratio "),
                r_squared: grab("R squared "),
                sharpe: grab("Sharpe ratio "),
                std_dev: grab("Standard deviation "),
            };
            if m.sharpe.is_some() || m.std_dev.is_some() || m.beta.is_some() {
                risk.push(m);
            }
        }
        let t = html_text(&rhtml);
        benchmark = t.split("Benchmark used:").nth(1).map(|r| r.split(" Fund ").next().unwrap_or(r).trim().to_string()).filter(|s| !s.is_empty() && s.len() < 120);
        risk_as_of = t
            .split("As of ")
            .skip(1)
            .find_map(|r| {
                let w: Vec<&str> = r.split_whitespace().take(3).collect();
                (w.len() == 3 && w[2].trim_end_matches('.').chars().all(|c| c.is_ascii_digit())).then(|| w.join(" ").trim_end_matches('.').to_string())
            });
    }
    Ok(FundInfo {
        id: isin.to_string(),
        name,
        source: format!("Financial Times / Morningstar ({symbol})"),
        facts,
        risk,
        benchmark,
        risk_as_of,
        ongoing_charge_pct,
        fetched: String::new(),
    })
}

fn fetch_dgs_info(code: &str) -> Result<FundInfo> {
    let url = format!("https://comparadorfondos.com/plans/{code}");
    let mut resp = agent()
        .get(&url)
        .header("Accept", "text/html,application/xhtml+xml")
        .call()
        .with_context(|| format!("GET {url}"))?;
    let html = resp.body_mut().with_config().limit(50_000_000).read_to_string()?;
    let s = json_unescaped(&html);
    let field = |key: &str| -> Option<String> {
        let k = format!("\"{key}\":\"");
        let rest = s.split(&k).nth(1)?;
        let v = rest.split('"').next()?.trim();
        (!v.is_empty() && v.len() < 200).then(|| v.replace("\\u0026", "&"))
    };
    let num_field = |key: &str| -> Option<f64> {
        let k = format!("\"{key}\":");
        let rest = s.split(&k).nth(1)?;
        rest.split(|c| c == ',' || c == '}').next()?.trim().parse().ok()
    };
    let fee = |kind: &str| -> Option<f64> {
        let k = format!("{{\"type\":\"{kind}\",\"percentage\":");
        let rest = s.split(&k).nth(1)?;
        rest.split(|c| c == ',' || c == '}').next()?.trim().parse().ok()
    };
    let name = field("show_name").or_else(|| parse_dgs_field(&html, code, "name")).unwrap_or_else(|| code.to_string());
    let mut facts: Vec<(String, String)> = vec![("Identifier".into(), format!("{code} (DGS code, Spanish pension plan)"))];
    let mut push = |k: &str, v: Option<String>| {
        if let Some(v) = v {
            facts.push((k.into(), v));
        }
    };
    push("Plan type", field("modality").map(|v| translate_es(&v)));
    push("Category", field("planTypeName").map(|v| translate_es(&v)));
    push("Status", field("status").map(|v| translate_es(&v)));
    push("Management company", field("management_company_name"));
    push("Depositary", field("depositary_name"));
    push("Approval date", field("approval_date"));
    push("Currency", field("currency"));
    push("Minimum investment", num_field("minInvestment").map(|v| format!("€{v}")));
    let mgmt = fee("management");
    push("Management fee", mgmt.map(|v| format!("{v}%")));
    push("Depositary fee", fee("depositary").map(|v| format!("{v}%")));
    push("Subscription fee", fee("subscription").map(|v| format!("{v}%")));
    push("Redemption fee", fee("redemption").map(|v| format!("{v}%")));
    push("Last NAV date", field("lastPriceDate").map(|d| d.chars().take(10).collect()));
    Ok(FundInfo {
        id: code.to_string(),
        name,
        source: "comparadorfondos.com (DGS register data)".into(),
        facts,
        risk: vec![],
        benchmark: None,
        risk_as_of: None,
        ongoing_charge_pct: mgmt,
        fetched: String::new(),
    })
}

/// English names of the Spanish pension-plan register values shown in the factsheet;
/// unknown values are kept as published.
fn translate_es(v: &str) -> String {
    let map = [
        ("Individual aportación definida", "Individual, defined contribution"),
        ("Individual", "Individual"),
        ("Empleo aportación definida", "Occupational, defined contribution"),
        ("Asociado aportación definida", "Associated, defined contribution"),
        ("Activa / Autorizado", "Active / authorised"),
        ("Renta variable internacional", "International equity"),
        ("Renta variable", "Equity"),
        ("Renta variable mixta", "Mixed equity"),
        ("Renta fija mixta", "Mixed fixed income"),
        ("Renta fija largo plazo", "Long-term fixed income"),
        ("Renta fija corto plazo", "Short-term fixed income"),
        ("Renta fija", "Fixed income"),
        ("Garantizados", "Guaranteed"),
        ("Monetario", "Money market"),
    ];
    map.iter().find(|(es, _)| es.eq_ignore_ascii_case(v)).map(|(_, en)| en.to_string()).unwrap_or_else(|| v.to_string())
}

// ------------------------------------------------------ interest-rate outlook

/// Policy rates and the latest official projections of the ECB and the US Federal Reserve.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RatesOutlook {
    /// ECB key rates: (name, %, date)
    pub ecb_rates: Vec<(String, f64, String)>,
    /// Name of the latest ECB/Eurosystem staff projection exercise (e.g. "December 2026")
    pub ecb_exercise: Option<String>,
    /// ECB staff projections per year: 3-month EURIBOR assumption, 10-year yield assumption,
    /// HICP inflation, real GDP growth, unemployment (all %)
    pub ecb_proj: Vec<EcbProjectionYear>,
    /// Fed funds target range (lower, upper, date)
    pub fed_target: Option<(f64, f64, String)>,
    /// FOMC Summary of Economic Projections per year
    pub fed_proj: Vec<FedProjectionYear>,
    /// FOMC longer-run median of the fed funds rate and the SEP date
    pub fed_longer_run: Option<(f64, String)>,
    pub fetched: String,
    /// Sources that failed (shown in the report)
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct EcbProjectionYear {
    pub year: i32,
    pub euribor_3m: Option<f64>,
    pub yield_10y: Option<f64>,
    pub inflation: Option<f64>,
    pub gdp: Option<f64>,
    pub unemployment: Option<f64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FedProjectionYear {
    pub year: i32,
    /// Median, lowest and highest participant projection of the fed funds rate (end of year)
    pub median: Option<f64>,
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub pce_inflation: Option<f64>,
    pub gdp: Option<f64>,
    pub unemployment: Option<f64>,
}

fn csv_rows(text: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut lines = text.lines();
    let header: Vec<String> = lines.next().unwrap_or("").split(',').map(|s| s.trim().to_string()).collect();
    let rows = lines.map(|l| l.split(',').map(|s| s.trim().to_string()).collect()).collect();
    (header, rows)
}

/// FRED series as (date, value) — keyless CSV download. FRED's CDN silently drops requests
/// (they hang until the timeout) from browser-like or bare `name/version` User-Agents; an
/// application User-Agent with a contact URL is accepted.
fn fred(series: &str, since: &str) -> Result<Vec<(String, f64)>> {
    let url = format!("https://fred.stlouisfed.org/graph/fredgraph.csv?id={series}&cosd={since}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("my-portfolio-analysis/", env!("CARGO_PKG_VERSION"), " (+", env!("CARGO_PKG_REPOSITORY"), ")"))
        .build()
        .into();
    let mut resp = agent.get(&url).call().with_context(|| format!("GET {url}"))?;
    let text = resp.body_mut().read_to_string()?;
    let (_, rows) = csv_rows(&text);
    Ok(rows.into_iter().filter_map(|r| Some((r.first()?.clone(), r.get(1)?.parse().ok()?))).collect())
}

pub fn fetch_rates_outlook() -> RatesOutlook {
    use chrono::Datelike;
    let today = chrono::Local::now().date_naive();
    let mut out = RatesOutlook { fetched: today.format("%Y-%m-%d").to_string(), ..Default::default() };

    // ECB key interest rates
    for (key, name) in [
        ("FM/D.U2.EUR.4F.KR.DFR.LEV", "Deposit facility rate"),
        ("FM/D.U2.EUR.4F.KR.MRR_FR.LEV", "Main refinancing operations rate"),
        ("FM/D.U2.EUR.4F.KR.MLFR.LEV", "Marginal lending facility rate"),
    ] {
        match ecb_last(key) {
            Ok((d, v)) => out.ecb_rates.push((name.into(), v, d)),
            Err(e) => out.errors.push(format!("ECB {name}: {e}")),
        }
    }

    // ECB / Eurosystem staff macroeconomic projections (latest exercise)
    let y = today.year() % 100;
    let mut exercises = vec![];
    for yy in [y, y - 1] {
        for (code, month) in [("A", "December"), ("G", "September"), ("S", "June"), ("W", "March")] {
            exercises.push((format!("{code}{yy:02}"), format!("{month} 20{yy:02}")));
        }
    }
    let keys = exercises.iter().map(|e| e.0.as_str()).collect::<Vec<_>>().join("+");
    let url = format!(
        "https://data-api.ecb.europa.eu/service/data/MPD/A.U2.STN+LTN+HIC+YER+URX.A+I+F.{keys}.0000?format=csvdata&detail=dataonly&startPeriod={}",
        today.year() - 1
    );
    match get_text(&url) {
        Ok(text) => {
            let (h, rows) = csv_rows(&text);
            let col = |n: &str| h.iter().position(|c| c == n);
            if let (Some(ci), Some(ce), Some(ct), Some(cv)) = (col("PD_ITEM"), col("PD_SEAS_EX"), col("TIME_PERIOD"), col("OBS_VALUE")) {
                if let Some((code, label)) = exercises.iter().find(|(c, _)| rows.iter().any(|r| r.get(ce) == Some(c))) {
                    out.ecb_exercise = Some(label.clone());
                    let mut years: std::collections::BTreeMap<i32, EcbProjectionYear> = Default::default();
                    for r in rows.iter().filter(|r| r.get(ce) == Some(code)) {
                        let (Some(yr), Some(v)) = (r.get(ct).and_then(|s| s.parse::<i32>().ok()), r.get(cv).and_then(|s| s.parse::<f64>().ok())) else {
                            continue;
                        };
                        if yr < today.year() {
                            continue;
                        }
                        let e = years.entry(yr).or_insert_with(|| EcbProjectionYear { year: yr, ..Default::default() });
                        match r.get(ci).map(|s| s.as_str()) {
                            Some("STN") => e.euribor_3m = Some(v),
                            Some("LTN") => e.yield_10y = Some(v),
                            Some("HIC") => e.inflation = Some(v),
                            Some("YER") => e.gdp = Some(v),
                            Some("URX") => e.unemployment = Some(v),
                            _ => {}
                        }
                    }
                    out.ecb_proj = years.into_values().collect();
                }
            }
            if out.ecb_proj.is_empty() {
                out.errors.push("ECB staff projections: no data".into());
            }
        }
        Err(e) => out.errors.push(format!("ECB staff projections: {e}")),
    }

    // Federal Reserve: target range and FOMC Summary of Economic Projections (via FRED)
    let since = format!("{}-01-01", today.year() - 1);
    match (fred("DFEDTARL", &since), fred("DFEDTARU", &since)) {
        (Ok(l), Ok(u)) => {
            if let (Some(l), Some(u)) = (l.last(), u.last()) {
                out.fed_target = Some((l.1, u.1, u.0.clone()));
            }
        }
        (Err(e), _) | (_, Err(e)) => out.errors.push(format!("Fed target range: {e}")),
    }
    let mut fed: std::collections::BTreeMap<i32, FedProjectionYear> = Default::default();
    let series: [(&str, fn(&mut FedProjectionYear, f64)); 6] = [
        ("FEDTARMD", |p, v| p.median = Some(v)),
        ("FEDTARRL", |p, v| p.low = Some(v)),
        ("FEDTARRH", |p, v| p.high = Some(v)),
        ("PCECTPIMD", |p, v| p.pce_inflation = Some(v)),
        ("GDPC1MD", |p, v| p.gdp = Some(v)),
        ("UNRATEMD", |p, v| p.unemployment = Some(v)),
    ];
    for (id, set) in series {
        match fred(id, &since) {
            Ok(v) => {
                for (d, x) in v {
                    let Some(yr) = d.get(..4).and_then(|s| s.parse::<i32>().ok()) else { continue };
                    if yr < today.year() {
                        continue;
                    }
                    set(fed.entry(yr).or_insert_with(|| FedProjectionYear { year: yr, ..Default::default() }), x);
                }
            }
            Err(e) => out.errors.push(format!("FOMC projections {id}: {e}")),
        }
    }
    out.fed_proj = fed.into_values().collect();
    match fred("FEDTARMDLR", &since) {
        Ok(v) => out.fed_longer_run = v.last().map(|(d, x)| (*x, d.clone())),
        Err(e) => out.errors.push(format!("FOMC longer run: {e}")),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_th_td_tables() {
        let html = r#"<table><tr><th class="x">Ongoing charge</th><td>0.12%</td></tr><tr><th>Launch date</th><td><span>20 Mar 2018</span></td></tr><tr><th>Exit</th><td>--</td></tr></table>"#;
        let p = th_td_pairs(html);
        assert_eq!(p, vec![("Ongoing charge".into(), "0.12%".into()), ("Launch date".into(), "20 Mar 2018".into())]);
        assert_eq!(parse_signed("+0.91"), Some(0.91));
        assert_eq!(parse_signed("10.36%"), Some(10.36));
        assert_eq!(parse_signed("--"), None);
    }

    /// Requires network: `cargo test -- --ignored --nocapture fund_info_and_rates`
    #[test]
    #[ignore]
    fn fund_info_and_rates() {
        for id in ["IE00B4L5Y983", "IE00BKM4GZ66", "N5138"] {
            let f = fetch_fund_info(id).unwrap();
            println!("{f:#?}");
            assert!(!f.facts.is_empty());
        }
        let r = fetch_rates_outlook();
        println!("{r:#?}");
        assert!(r.fed_target.is_some() && !r.ecb_rates.is_empty() && !r.ecb_proj.is_empty() && !r.fed_proj.is_empty());
    }
    #[test]
    fn isin_check() {
        assert!(is_valid_isin("IE00B4L5Y983"));
        assert!(is_valid_isin("IE00B03HCZ61"));
        assert!(is_valid_isin("LU0996182563"));
        assert!(!is_valid_isin("IE00B4L5Y984"));
    }

    #[test]
    fn dgs_codes() {
        assert_eq!(dgs_code("N5138").as_deref(), Some("N5138"));
        assert_eq!(dgs_code("n-21").as_deref(), Some("N0021"));
        assert_eq!(dgs_code(" F 0123 ").as_deref(), Some("F0123"));
        assert!(dgs_code("IE00B4L5Y983").is_none());
        assert!(dgs_code("N12345").is_none());
        assert!(dgs_code("0P0001CLDJ").is_none());
        assert!(is_valid_id("N5138") && is_valid_id("IE00B4L5Y983") && !is_valid_id("0P0001CLDJ"));
    }

    /// Requires network: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn fetch_pension_plan() {
        let h = fetch_history("N5138").unwrap();
        assert_eq!(h.info.isin, "N5138");
        assert!(h.prices.len() > 1000, "{}", h.prices.len());
        assert!(h.info.name.contains("Indexa"), "{}", h.info.name);
        println!("{} ({}) {} points, last {:?}", h.info.name, h.info.currency, h.prices.len(), h.prices.last());
    }

    /// Requires network: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn resolve_morningstar_id() {
        let (isin, name) = resolve_isin("0P0001CLDJ").unwrap();
        assert_eq!(isin, "IE00BYX5NF50");
        assert!(name.contains("Japan"));
        let h = fetch_history("0P0001CLDJ").unwrap();
        assert_eq!(h.info.isin, "IE00BYX5NF50");
        assert!(h.prices.len() > 100);
        println!("{} last {:?}", h.info.name, h.prices.last());
    }
}
