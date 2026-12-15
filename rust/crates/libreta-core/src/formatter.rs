use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{Datelike, Duration, NaiveDate};
use indexmap::IndexMap;
use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;

use crate::error::{Error, Result};
use crate::files::{BookFiles, DiskFiles, full_path};
use crate::payloads::UnitPayload;
use crate::schema::{
    FormatSpec, FormatSpecOverride, FormatsFile, FormatsOverride, decode_formats_override,
    parse_yaml,
};

const ISO_DATE: &str = "yyyy-MM-dd";
const BUILTIN_FORMATS_YAML: &str = include_str!("../../../../src/Libreta/formats.yaml");

fn epoch_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(1899, 12, 30).unwrap()
}

fn built_in_override() -> &'static FormatsOverride {
    static BUILT_IN: OnceLock<FormatsOverride> = OnceLock::new();
    BUILT_IN.get_or_init(|| {
        parse_yaml(
            BUILTIN_FORMATS_YAML,
            "formats.yaml",
            decode_formats_override,
        )
        .expect("built-in formats.yaml must be valid")
    })
}

#[derive(Clone, Debug)]
pub struct Formatter {
    formats: FormatsFile,
}

impl Formatter {
    pub fn new(formats: FormatsFile) -> Self {
        Self { formats }
    }

    pub fn unresolved(&self) -> &str {
        &self.formats.unresolved
    }

    pub fn dash(&self) -> &str {
        &self.formats.dash
    }

    pub fn zero(&self) -> Option<&str> {
        self.formats.zero.as_deref()
    }

    pub fn default_units(&self) -> Option<&str> {
        self.formats.default_units.as_deref()
    }

    /// A calculated or hardcoded zero may read as a dash; a sourced fact keeps its printed zero.
    pub fn format_calculated(&self, units: Option<&str>, amount: f64) -> Result<String> {
        if amount == 0.0
            && let Some(zero) = &self.formats.zero
        {
            return Ok(zero.clone());
        }
        self.format(units, amount)
    }

    /// `None` for units with no format, which fail when displayed rather than here.
    pub fn is_date(&self, units: Option<&str>) -> Option<bool> {
        self.find(units).map(|spec| spec.date.is_some())
    }

    /// `None` for units with no format, which fail when displayed rather than here.
    pub fn is_text(&self, units: Option<&str>) -> Option<bool> {
        self.find(units).map(|spec| spec.text)
    }

    fn find(&self, units: Option<&str>) -> Option<&FormatSpec> {
        let key = units.or(self.formats.default_units.as_deref());
        match key {
            None => Some(&self.formats.plain),
            Some(k) => self.formats.formats.get(k),
        }
    }

    pub fn units(&self) -> IndexMap<String, UnitPayload> {
        let mut units = IndexMap::new();
        if self.formats.default_units.is_none()
            && self.formats.plain.date.is_none()
            && !self.formats.plain.text
        {
            units.insert(String::new(), unit_payload(&self.formats.plain));
        }
        for (name, spec) in &self.formats.formats {
            if spec.date.is_none() && !spec.text {
                units.insert(name.clone(), unit_payload(spec));
            }
        }
        units
    }

    pub fn defines(&self, units: Option<&str>) -> bool {
        let key = units.or(self.formats.default_units.as_deref());
        match key {
            None => true,
            Some(k) => self.formats.formats.contains_key(k),
        }
    }

    pub fn spec(&self, units: Option<&str>) -> Result<&FormatSpec> {
        let key = units.or(self.formats.default_units.as_deref());
        match key {
            None => Ok(&self.formats.plain),
            Some(k) => self.formats.formats.get(k).ok_or_else(|| {
                Error::Format(format!(
                    "No format defined for units '{k}'. Add it to formats.yaml."
                ))
            }),
        }
    }

    pub fn format(&self, units: Option<&str>, amount: f64) -> Result<String> {
        let spec = self.spec(units)?;
        if let Some(pattern) = &spec.date {
            return Ok(format_date(pattern, amount));
        }

        let scaled = amount * spec.scale;
        let decimals = spec.decimals.max(0) as usize;
        let abs_str = format!("{:.*}", decimals, scaled.abs());
        let formatted_num = apply_number_separators(&abs_str, &spec.separator, &spec.decimal);
        let text = format!("{}{}{}", spec.prefix, formatted_num, spec.suffix);

        if scaled >= 0.0 {
            Ok(text)
        } else if spec.negative == "parentheses" {
            Ok(format!("({text})"))
        } else {
            Ok(format!("-{text}"))
        }
    }

    /// Whether formatting this value loses precision compared to `exact`.
    pub fn is_rounded(&self, units: Option<&str>, amount: f64) -> Result<bool> {
        let spec = self.spec(units)?;
        if spec.text {
            return Ok(false);
        }
        if let Some(pattern) = &spec.date {
            return Ok(format_date(pattern, amount) != format_date(ISO_DATE, amount));
        }
        if amount == 0.0 || !amount.is_finite() {
            return Ok(false);
        }
        let scaled = amount * spec.scale;
        if !scaled.is_finite() || amount.abs() > 1e25 || scaled.abs() > 1e25 {
            return Ok(false);
        }
        let (Some(d_amount), Some(d_scale)) =
            (to_csharp_decimal(amount), to_csharp_decimal(spec.scale))
        else {
            return Ok(false);
        };
        let Some(exact) = d_amount.checked_mul(d_scale) else {
            return Ok(false);
        };
        if exact.is_zero() {
            return Ok(true);
        }
        let rounded = exact.round_dp_with_strategy(
            spec.decimals.max(0) as u32,
            RoundingStrategy::MidpointAwayFromZero,
        );
        Ok(rounded != exact)
    }

    pub fn exact_for(&self, units: Option<&str>, amount: f64) -> Result<String> {
        if self.spec(units)?.date.is_some() {
            Ok(format_date(ISO_DATE, amount))
        } else {
            Ok(Self::exact(amount))
        }
    }

    pub fn exact(amount: f64) -> String {
        format_exact(amount)
    }

    pub fn try_parse_date(text: &str) -> Option<f64> {
        let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
        let days = (date - epoch_date()).num_days();
        Some(days as f64)
    }

    pub fn end_of_month(serial: f64, months: f64) -> f64 {
        let base = to_date(serial);
        let delta = months.trunc() as i64;
        let total_months = (base.year() as i64) * 12 + (base.month() as i64 - 1) + delta;
        let new_year = total_months.div_euclid(12) as i32;
        let new_month = (total_months.rem_euclid(12) + 1) as u32;
        let last_day = days_in_month(new_year, new_month);
        let moved = NaiveDate::from_ymd_opt(new_year, new_month, last_day).unwrap();
        (moved - epoch_date()).num_days() as f64
    }

    pub fn load(
        view_folder: &Path,
        book_root: &Path,
        source: &dyn BookFiles,
    ) -> Result<FormatsFile> {
        let paths = Self::locate_all(view_folder, book_root, source)?;
        Self::load_paths(&paths, source)
    }

    pub fn load_disk(view_folder: &Path, book_root: &Path) -> Result<FormatsFile> {
        Self::load(view_folder, book_root, &DiskFiles::INSTANCE)
    }

    pub fn load_paths(paths: &[PathBuf], source: &dyn BookFiles) -> Result<FormatsFile> {
        let mut formats = FormatsFile::default();
        let (built_in_defaults, built_ins) =
            merge_layers(&mut formats, &[built_in_override().clone()]);

        let mut layers = Vec::with_capacity(paths.len());
        for path in paths.iter().rev() {
            let path_str = path.to_string_lossy().into_owned();
            let text = source.read_all_text(path)?;
            layers.push(parse_yaml(&text, &path_str, decode_formats_override)?);
        }
        let (defaults, format_overrides) = merge_layers(&mut formats, &layers);

        let fallback = FormatSpec::default();
        let none = FormatSpecOverride::default();

        let resolve = |format: &FormatSpecOverride, built_in: &FormatSpecOverride| -> FormatSpec {
            FormatSpec {
                scale: format
                    .scale
                    .or(defaults.scale)
                    .or(built_in.scale)
                    .or(built_in_defaults.scale)
                    .unwrap_or(fallback.scale),
                decimals: format
                    .decimals
                    .or(defaults.decimals)
                    .or(built_in.decimals)
                    .or(built_in_defaults.decimals)
                    .unwrap_or(fallback.decimals),
                separator: format
                    .separator
                    .clone()
                    .or_else(|| defaults.separator.clone())
                    .or_else(|| built_in.separator.clone())
                    .or_else(|| built_in_defaults.separator.clone())
                    .unwrap_or_else(|| fallback.separator.clone()),
                decimal: format
                    .decimal
                    .clone()
                    .or_else(|| defaults.decimal.clone())
                    .or_else(|| built_in.decimal.clone())
                    .or_else(|| built_in_defaults.decimal.clone())
                    .unwrap_or_else(|| fallback.decimal.clone()),
                prefix: format
                    .prefix
                    .clone()
                    .or_else(|| defaults.prefix.clone())
                    .or_else(|| built_in.prefix.clone())
                    .or_else(|| built_in_defaults.prefix.clone())
                    .unwrap_or_else(|| fallback.prefix.clone()),
                suffix: format
                    .suffix
                    .clone()
                    .or_else(|| defaults.suffix.clone())
                    .or_else(|| built_in.suffix.clone())
                    .or_else(|| built_in_defaults.suffix.clone())
                    .unwrap_or_else(|| fallback.suffix.clone()),
                negative: format
                    .negative
                    .clone()
                    .or_else(|| defaults.negative.clone())
                    .or_else(|| built_in.negative.clone())
                    .or_else(|| built_in_defaults.negative.clone())
                    .unwrap_or_else(|| fallback.negative.clone()),
                date: format
                    .date
                    .clone()
                    .or_else(|| defaults.date.clone())
                    .or_else(|| built_in.date.clone())
                    .or_else(|| built_in_defaults.date.clone()),
                text: format
                    .text
                    .or(defaults.text)
                    .or(built_in.text)
                    .or(built_in_defaults.text)
                    .unwrap_or(fallback.text),
            }
        };

        formats.plain = resolve(&none, &none);

        let mut all_units: Vec<String> = built_ins.keys().cloned().collect();
        for key in format_overrides.keys() {
            if !built_ins.contains_key(key) {
                all_units.push(key.clone());
            }
        }
        for unit in all_units {
            let built_in = if format_overrides.contains_key(&unit) {
                &none
            } else {
                built_ins.get(&unit).unwrap_or(&none)
            };
            let over = format_overrides.get(&unit).unwrap_or(&none);
            formats.formats.insert(unit, resolve(over, built_in));
        }

        Ok(formats)
    }

    pub fn locate_all(
        view_folder: &Path,
        book_root: &Path,
        source: &dyn BookFiles,
    ) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        let boundary = inheritance_root(book_root, source)?;
        let mut current = Some(full_path(view_folder)?);

        while let Some(dir) = current {
            let candidate = dir.join("formats.yaml");
            if source.file_exists(&candidate) {
                paths.push(candidate);
            }
            if dir == boundary {
                return Ok(paths);
            }
            current = dir.parent().map(Path::to_path_buf);
        }

        Err(Error::InvalidData(format!(
            "'{}' is not inside the format inheritance root '{}'.",
            view_folder.display(),
            boundary.display()
        )))
    }
}

fn to_csharp_decimal(x: f64) -> Option<Decimal> {
    if !x.is_finite() {
        return None;
    }
    if x == 0.0 {
        return Some(Decimal::ZERO);
    }
    let raw = format!("{x:.14e}");
    let (mantissa, exp) = raw.split_once('e')?;
    let trimmed = if mantissa.contains('.') {
        mantissa.trim_end_matches('0').trim_end_matches('.')
    } else {
        mantissa
    };
    let sci = format!("{trimmed}e{exp}");
    match Decimal::from_scientific(&sci) {
        Ok(d) => Some(d),
        Err(rust_decimal::Error::Underflow) => Some(Decimal::ZERO),
        Err(_) => None,
    }
}

fn unit_payload(spec: &FormatSpec) -> UnitPayload {
    UnitPayload {
        scale: spec.scale,
        prefix: spec.prefix.clone(),
        suffix: spec.suffix.clone(),
        separator: spec.separator.clone(),
        decimal: spec.decimal.clone(),
    }
}

fn inheritance_root(book_root: &Path, source: &dyn BookFiles) -> Result<PathBuf> {
    let full_book_root = full_path(book_root)?;
    let mut cur = Some(full_book_root.clone());
    while let Some(dir) = cur {
        let marker = dir.join(".git");
        if source.directory_exists(&marker) || source.file_exists(&marker) {
            return Ok(dir);
        }
        cur = dir.parent().map(Path::to_path_buf);
    }

    let mut cur = Some(full_book_root.clone());
    while let Some(dir) = cur {
        if source.file_exists(&dir.join("formats.yaml")) {
            return Ok(dir);
        }
        cur = dir.parent().map(Path::to_path_buf);
    }

    Ok(full_book_root)
}

fn merge_layers(
    formats: &mut FormatsFile,
    layers: &[FormatsOverride],
) -> (FormatSpecOverride, IndexMap<String, FormatSpecOverride>) {
    let mut defaults = FormatSpecOverride::default();
    let mut format_overrides: IndexMap<String, FormatSpecOverride> = IndexMap::new();

    for overrides in layers {
        if let Some(u) = &overrides.defaults.units {
            formats.default_units = Some(u.clone());
        }
        if let Some(u) = &overrides.defaults.unresolved {
            formats.unresolved = u.clone();
        }
        if let Some(d) = &overrides.defaults.dash {
            formats.dash = d.clone();
        }
        if let Some(z) = &overrides.defaults.zero {
            formats.zero = Some(z.clone());
        }
        apply_spec_override(&mut defaults, &overrides.defaults.spec);

        for (units, over) in &overrides.formats {
            let entry = format_overrides.entry(units.clone()).or_default();
            apply_spec_override(entry, over);
        }
    }

    (defaults, format_overrides)
}

fn apply_spec_override(target: &mut FormatSpecOverride, src: &FormatSpecOverride) {
    if src.scale.is_some() {
        target.scale = src.scale;
    }
    if src.decimals.is_some() {
        target.decimals = src.decimals;
    }
    if src.separator.is_some() {
        target.separator = src.separator.clone();
    }
    if src.decimal.is_some() {
        target.decimal = src.decimal.clone();
    }
    if src.prefix.is_some() {
        target.prefix = src.prefix.clone();
    }
    if src.suffix.is_some() {
        target.suffix = src.suffix.clone();
    }
    if src.negative.is_some() {
        target.negative = src.negative.clone();
    }
    if src.date.is_some() {
        target.date = src.date.clone();
    }
    if src.text.is_some() {
        target.text = src.text;
    }
}

/// Formats `f64` matching .NET 10 `double.ToString("R", CultureInfo.InvariantCulture)`.
pub fn format_exact(amount: f64) -> String {
    if amount.is_nan() {
        return "NaN".to_string();
    }
    if amount.is_infinite() {
        return if amount.is_sign_negative() {
            "-Infinity".to_string()
        } else {
            "Infinity".to_string()
        };
    }
    if amount == 0.0 {
        return if amount.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }

    let mut buf = ryu::Buffer::new();
    let raw = buf.format_finite(amount);
    let (negative, rest) = match raw.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, raw),
    };
    let (mantissa, exp_part) = match rest.split_once('e') {
        Some((m, e)) => (m, e.parse::<i32>().unwrap()),
        None => (rest, 0),
    };

    let dot_pos = mantissa.find('.').unwrap_or(mantissa.len());
    let mut raw_digits = String::with_capacity(mantissa.len());
    for b in mantissa.bytes() {
        if b != b'.' {
            raw_digits.push(b as char);
        }
    }
    let first_nz = raw_digits.bytes().position(|b| b != b'0').unwrap_or(0);
    let exp10 = exp_part + (dot_pos as i32) - (first_nz as i32) - 1;
    let digits = raw_digits[first_nz..].trim_end_matches('0');

    let mut out = String::new();
    if negative {
        out.push('-');
    }

    if (-4..=16).contains(&exp10) {
        if exp10 < 0 {
            out.push_str("0.");
            for _ in 0..(-exp10 - 1) {
                out.push('0');
            }
            out.push_str(digits);
        } else {
            let int_digits = (exp10 as usize) + 1;
            if digits.len() <= int_digits {
                out.push_str(digits);
                for _ in 0..(int_digits - digits.len()) {
                    out.push('0');
                }
            } else {
                out.push_str(&digits[..int_digits]);
                out.push('.');
                out.push_str(&digits[int_digits..]);
            }
        }
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('E');
        if exp10 >= 0 {
            out.push('+');
        } else {
            out.push('-');
        }
        let abs_exp = exp10.unsigned_abs();
        if abs_exp < 10 {
            out.push('0');
        }
        out.push_str(&abs_exp.to_string());
    }

    out
}

fn apply_number_separators(abs_str: &str, separator: &str, decimal: &str) -> String {
    let (int_part, frac_part) = match abs_str.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (abs_str, None),
    };

    let grouped = if separator.is_empty() || int_part.len() <= 3 {
        int_part.to_string()
    } else {
        let bytes = int_part.as_bytes();
        let mut out = String::with_capacity(int_part.len() + int_part.len() / 3 * separator.len());
        let first_group = bytes.len() % 3;
        let mut idx = 0;
        if first_group > 0 {
            out.push_str(&int_part[..first_group]);
            idx = first_group;
            if idx < bytes.len() {
                out.push_str(separator);
            }
        }
        while idx < bytes.len() {
            out.push_str(&int_part[idx..idx + 3]);
            idx += 3;
            if idx < bytes.len() {
                out.push_str(separator);
            }
        }
        out
    };

    match frac_part {
        Some(f) => format!("{grouped}{decimal}{f}"),
        None => grouped,
    }
}

fn to_date(serial: f64) -> NaiveDate {
    let days = serial.floor() as i64;
    epoch_date() + Duration::days(days)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let first_of_next = NaiveDate::from_ymd_opt(next_year, next_month, 1).unwrap();
    (first_of_next - Duration::days(1)).day()
}

pub fn format_date(pattern: &str, serial: f64) -> String {
    let date = to_date(serial);
    format_dotnet_date(pattern, date)
}

fn format_dotnet_date(pattern: &str, date: NaiveDate) -> String {
    const MONTHS_FULL: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const MONTHS_SHORT: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const DAYS_FULL: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const DAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            if i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            let quote = ch;
            i += 1;
            while i < chars.len() && chars[i] != quote {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                } else {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            if i < chars.len() {
                i += 1;
            }
            continue;
        }

        if matches!(ch, 'y' | 'M' | 'd') {
            let mut j = i + 1;
            while j < chars.len() && chars[j] == ch {
                j += 1;
            }
            let count = j - i;
            match ch {
                'y' => {
                    let year = date.year();
                    match count {
                        1 => out.push_str(&(year % 100).to_string()),
                        2 => out.push_str(&format!("{:02}", year % 100)),
                        3 => out.push_str(&format!("{year:03}")),
                        _ => out.push_str(&format!("{year:0width$}", width = count)),
                    }
                }
                'M' => {
                    let m = date.month0() as usize;
                    match count {
                        1 => out.push_str(&(m + 1).to_string()),
                        2 => out.push_str(&format!("{:02}", m + 1)),
                        3 => out.push_str(MONTHS_SHORT[m]),
                        _ => out.push_str(MONTHS_FULL[m]),
                    }
                }
                'd' => {
                    let weekday = date.weekday().num_days_from_sunday() as usize;
                    match count {
                        1 => out.push_str(&date.day().to_string()),
                        2 => out.push_str(&format!("{:02}", date.day())),
                        3 => out.push_str(DAYS_SHORT[weekday]),
                        _ => out.push_str(DAYS_FULL[weekday]),
                    }
                }
                _ => unreachable!(),
            }
            i = j;
            continue;
        }

        out.push(ch);
        i += 1;
    }

    out
}
