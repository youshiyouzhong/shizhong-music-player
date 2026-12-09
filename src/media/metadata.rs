use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use regex::Regex;
use smallvec::SmallVec;

use crate::media::numbering::{NumberDisplayMode, parse_track_number};

/// 老 mp3 标签乱码兜底：ID3v2.3 及更早的文本帧只声明 latin1/UTF-16，很多老华语文件
/// 往 latin1 帧里塞了 GBK 或 Big5 字节，读出来就是「ÅÓÁú」这种全落在 latin1 码位的怪串。
///
/// 判定尽量保守，下面四条同时成立才改写：
/// 1. 整串能反推成单字节（纯 latin1，或 cp1252 才有的 š/™ 之类）；
/// 2. 高位字节至少 3 个，ASCII 为主的串不动；
/// 3. 按 GB18030 或 Big5 解出来没有非法字节；
/// 4. 解出来的非 ASCII 字符里汉字占八成以上，且不含日文假名
///    （假名说明这段字节落在 GBK 的符号区，解出来是「禣ド睲」这种假中文，
///    这时交给 Big5 再试一次，台湾老 mp3 就是「費玉清」被 GBK 解成「禣ド睲」）。
///
/// 第 4 条按「非 ASCII 字符」算占比而不是整串，带 `www.6621.com` 网址水印的老标题
/// 才修得回来，纯 ASCII 和正常西文标签仍然不动。
pub(crate) fn repair_mojibake(value: String) -> String {
    let bytes: Vec<u8> = if value.chars().all(|c| (c as u32) <= 0xFF) {
        value.chars().map(|c| c as u32 as u8).collect()
    } else {
        let (encoded, _, had_errors) = encoding_rs::WINDOWS_1252.encode(&value);
        if had_errors {
            return value;
        }
        encoded.into_owned()
    };

    if bytes.iter().filter(|byte| **byte >= 0x80).count() < 3 {
        return value;
    }

    // 大陆老 mp3 是 GBK，港台老 mp3 是 Big5：前者先试，不成立再试后者
    if let Some(decoded) = decode_chinese(&bytes, encoding_rs::GB18030) {
        return decoded;
    }
    if let Some(decoded) = decode_chinese(&bytes, encoding_rs::BIG5) {
        return decoded;
    }
    value
}

/// 按给定编码解一段单字节串，只有解出来是「像样的中文」才接受：
/// 没有非法字节、非 ASCII 字符里汉字占八成以上、不含日文假名。
fn decode_chinese(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> Option<String> {
    let (decoded, _, had_errors) = encoding.decode(bytes);
    // 有非法字节就压根不是这个编码
    if had_errors {
        return None;
    }
    let decoded = decoded.into_owned();

    let non_ascii = decoded
        .chars()
        .filter(|c| !c.is_ascii() && !c.is_whitespace())
        .count();
    if non_ascii == 0 {
        return None;
    }
    if decoded
        .chars()
        .any(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
    {
        return None;
    }
    let han = decoded
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .count();
    if han < 2 || han * 5 < non_ascii * 4 {
        return None;
    }
    Some(decoded)
}

pub fn parse_rg_float_str(value: &str) -> Option<f64> {
    value.trim().parse().ok()
}

pub fn parse_rg_gain_str(value: &str) -> Option<f64> {
    let s = value.trim();
    let s = if s.len() >= 2 && s[s.len() - 2..].eq_ignore_ascii_case("db") {
        s[..s.len() - 2].trim()
    } else {
        s
    };
    s.parse().ok()
}

pub fn parse_r128_gain_str(value: &str) -> Option<f64> {
    let v: i16 = value.trim().parse().ok()?;
    Some(v as f64 / 256.0)
}

#[derive(Debug, Clone)]
pub enum MetadataTag {
    Name(String),
    Artist(String),
    Artists(String),
    AlbumArtist(String),
    AlbumArtists(String),
    OriginalArtist(String),
    Composer(String),
    Album(String),
    Genre(String),
    Grouping(String),
    Bpm(u64),
    Compilation(bool),
    Date(String),
    TrackNumber(String),
    TrackTotal(u64),
    DiscNumber(String),
    DiscTotal(u64),
    Label(String),
    Catalog(String),
    Isrc(String),
    SortAlbum(String),
    ArtistSort(String),
    AlbumArtistSort(String),
    MbidAlbum(String),
    Lyrics(String),
    ReplayGainTrackGain(String),
    ReplayGainTrackPeak(String),
    ReplayGainAlbumGain(String),
    ReplayGainAlbumPeak(String),
    R128TrackGain(String),
    R128AlbumGain(String),
    DiscSubtitle(String),
    LoopStart(f64),
    LoopEnd(f64),
}

pub fn apply_tag(tag: MetadataTag, metadata: &mut Metadata) {
    match tag {
        MetadataTag::Name(v) => metadata.name = Some(v),
        MetadataTag::Artist(v) => metadata.artist = Some(v),
        MetadataTag::Artists(v) => push_unique(&mut metadata.artists, v),
        MetadataTag::AlbumArtist(v) => metadata.album_artist = Some(v),
        MetadataTag::AlbumArtists(v) => push_unique(&mut metadata.album_artist_keys, v),
        MetadataTag::OriginalArtist(v) => metadata.original_artist = Some(v),
        MetadataTag::Composer(v) => metadata.composer = Some(v),
        MetadataTag::Album(v) => metadata.album = Some(v),
        MetadataTag::Genre(v) => push_unique_genre(&mut metadata.genres, v),
        MetadataTag::Grouping(v) => metadata.grouping = Some(v),
        MetadataTag::Bpm(v) => metadata.bpm = Some(v),
        MetadataTag::Compilation(v) => metadata.compilation = v,
        MetadataTag::Date(v) => match parse_release_date(&v) {
            Some(ParsedReleaseDate::FullDate(date)) => {
                metadata.date = Some(date);
                metadata.year_month = None;
                metadata.year = None;
            }
            Some(ParsedReleaseDate::YearMonth(year, month)) if metadata.date.is_none() => {
                metadata.year_month = Some((year, month));
                metadata.year = None;
            }
            Some(ParsedReleaseDate::Year(year))
                if metadata.date.is_none() && metadata.year_month.is_none() =>
            {
                metadata.year = Some(year);
            }
            _ => {}
        },
        MetadataTag::TrackNumber(v) => {
            if let Some(parsed) = parse_track_number(&v) {
                metadata.track_current = Some(parsed.track);
                metadata.number_display_mode = metadata.number_display_mode.max(parsed.mode);
                if let Some(disc) = parsed.disc {
                    metadata.disc_current = Some(disc);
                }
                if let Some(max) = parsed.track_max {
                    metadata.track_max = Some(max);
                }
                if let Some(section) = parsed.section {
                    metadata.track_section = Some(section);
                }
            }
        }
        MetadataTag::TrackTotal(v) => metadata.track_max = Some(v),
        MetadataTag::DiscNumber(v) => {
            if let Some(parsed) = parse_disc_number(&v) {
                metadata.disc_current = Some(parsed.disc);
                if let Some(total) = parsed.disc_max {
                    metadata.disc_max = Some(total);
                }
                if let Some(subtitle) = parsed.disc_subtitle {
                    metadata.disc_subtitle = Some(subtitle);
                }
            }
        }
        MetadataTag::DiscTotal(v) => metadata.disc_max = Some(v),
        MetadataTag::Label(v) => metadata.label = Some(v),
        MetadataTag::Catalog(v) => metadata.catalog = Some(v),
        MetadataTag::Isrc(v) => metadata.isrc = Some(v),
        MetadataTag::SortAlbum(v) => metadata.sort_album = Some(v),
        MetadataTag::ArtistSort(v) => metadata.artist_sort = Some(v),
        MetadataTag::AlbumArtistSort(v) => metadata.album_artist_sort = Some(v),
        MetadataTag::MbidAlbum(v) => metadata.mbid_album = Some(v),
        MetadataTag::Lyrics(v) => metadata.lyrics = Some(v),
        MetadataTag::ReplayGainTrackGain(v) => {
            metadata.replaygain_track_gain = parse_rg_gain_str(&v);
        }
        MetadataTag::ReplayGainTrackPeak(v) => {
            metadata.replaygain_track_peak = parse_rg_float_str(&v);
        }
        MetadataTag::ReplayGainAlbumGain(v) => {
            metadata.replaygain_album_gain = parse_rg_gain_str(&v);
        }
        MetadataTag::ReplayGainAlbumPeak(v) => {
            metadata.replaygain_album_peak = parse_rg_float_str(&v);
        }
        MetadataTag::DiscSubtitle(v) => metadata.disc_subtitle = Some(v),
        MetadataTag::R128TrackGain(v) => {
            metadata.replaygain_track_gain = parse_r128_gain_str(&v);
        }
        MetadataTag::R128AlbumGain(v) => {
            metadata.replaygain_album_gain = parse_r128_gain_str(&v);
        }
        MetadataTag::LoopStart(v) => metadata.loop_start = Some(v),
        MetadataTag::LoopEnd(v) => metadata.loop_end = Some(v),
    }
}

fn push_unique(values: &mut SmallVec<[String; 2]>, value: String) {
    let value = value.trim();
    if !value.is_empty() && !values.iter().any(|existing| existing == value) {
        values.push(value.to_string());
    }
}

fn push_unique_genre(values: &mut SmallVec<[String; 2]>, value: String) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }

    let normalized = value.to_lowercase();
    if !values
        .iter()
        .any(|existing| existing.to_lowercase() == normalized)
    {
        values.push(value.to_string());
    }
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct Metadata {
    pub name: Option<String>,
    pub artist: Option<String>,
    pub artists: SmallVec<[String; 2]>,
    pub album_artist: Option<String>,
    /// Album artist claim parts: TSO2 split on "&" when every part claims a credited track artist,
    /// the individual ALBUMARTISTS credits, otherwise the raw TPE2 values.
    pub album_artist_keys: SmallVec<[String; 2]>,
    pub artist_sort: Option<String>,
    pub album_artist_sort: Option<String>,
    pub original_artist: Option<String>,
    pub composer: Option<String>,
    pub album: Option<String>,
    pub sort_album: Option<String>,
    pub genres: SmallVec<[String; 2]>,
    pub grouping: Option<String>,
    pub bpm: Option<u64>,
    pub compilation: bool,
    /// Release date metadata. Only one of `date`, `year_month`, or `year` should be set.
    pub date: Option<DateTime<Utc>>,
    /// Release year/month metadata for partial dates like `1995-06`.
    pub year_month: Option<(u16, u8)>,
    /// Optional year field. If the date or year_month field is filled, the year field will be
    /// empty. This field exists because some tagging software uses the date field as a year field,
    /// which cannot be handled properly as a date.
    pub year: Option<u16>,

    pub track_current: Option<u64>,
    pub track_max: Option<u64>,
    pub disc_current: Option<u64>,
    pub disc_max: Option<u64>,
    pub disc_subtitle: Option<String>,
    pub track_section: Option<u64>,
    pub number_display_mode: NumberDisplayMode,

    pub label: Option<String>,
    pub catalog: Option<String>,
    pub isrc: Option<String>,

    pub mbid_album: Option<String>,

    pub replaygain_track_gain: Option<f64>,
    pub replaygain_track_peak: Option<f64>,
    pub replaygain_album_gain: Option<f64>,
    pub replaygain_album_peak: Option<f64>,

    pub lyrics: Option<String>,

    pub loop_start: Option<f64>,
    pub loop_end: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedReleaseDate {
    FullDate(DateTime<Utc>),
    YearMonth(u16, u8),
    Year(u16),
}

fn utc_midnight(date: NaiveDate) -> DateTime<Utc> {
    DateTime::from_naive_utc_and_offset(date.and_time(NaiveTime::MIN), Utc)
}

fn parse_fixed_u16(value: &str, len: usize) -> Option<u16> {
    (value.len() == len && value.chars().all(|c| c.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

fn parse_fixed_u8(value: &str, len: usize) -> Option<u8> {
    (value.len() == len && value.chars().all(|c| c.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

/// Parses exact ISO release dates before the generic parser.
///
/// This preserves the original precision for `YYYY`, `YYYY-MM`, and `YYYY-MM-DD` values.
/// If a value is not ISO-like, we return `Ok(None)` so the generic parser can still handle
/// free-form tags like `May 25, 2021`. If a value does look ISO-like but is invalid, we return
/// `Err(())` so the generic parser does not silently invent a day or otherwise change precision.
fn parse_iso_release_date(value: &str) -> Result<Option<ParsedReleaseDate>, ()> {
    let value = value.trim();

    if !value.bytes().all(|byte| {
        byte.is_ascii_digit() || byte == b'-' || byte == b'.' || byte == b'/' || byte == b'_'
    }) {
        return Ok(None);
    }

    let mut parts = value.split(['-', '.', '/', '_']);
    let first = parts.next().ok_or(())?;
    let second = parts.next();
    let third = parts.next();

    if parts.next().is_some() {
        return Err(());
    }

    match (second, third) {
        (None, None) => parse_fixed_u16(first, 4)
            .map(ParsedReleaseDate::Year)
            .map(Some)
            .ok_or(()),
        (Some(month), None) => {
            let year = parse_fixed_u16(first, 4).ok_or(())?;
            let month = match parse_fixed_u8(month, 2) {
                Some(month @ 1..=12) => month,
                _ => return Err(()),
            };

            Ok(Some(ParsedReleaseDate::YearMonth(year, month)))
        }
        (Some(month), Some(day)) => {
            parse_fixed_u16(first, 4).ok_or(())?;
            parse_fixed_u8(month, 2).ok_or(())?;
            parse_fixed_u8(day, 2).ok_or(())?;

            NaiveDate::parse_from_str(value, "%Y-%m-%d")
                .map(|date| Some(ParsedReleaseDate::FullDate(utc_midnight(date))))
                .map_err(|_| ())
        }
        (None, Some(_)) => Err(()),
    }
}

pub fn parse_release_date(value: &str) -> Option<ParsedReleaseDate> {
    match parse_iso_release_date(value) {
        Ok(Some(date)) => Some(date),
        Err(()) => None,
        Ok(None) => {
            // Non-ISO dates still go through the generic parser, but we pin date-only values to
            // UTC midnight so they do not pick up local-current-time defaults.
            dateparser::parse_with(value.trim(), &Utc, NaiveTime::MIN)
                .ok()
                .map(ParsedReleaseDate::FullDate)
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct ParsedDiscNumber {
    pub disc: u64,
    pub disc_max: Option<u64>,
    pub disc_subtitle: Option<String>,
}

pub fn parse_disc_number(value: &str) -> Option<ParsedDiscNumber> {
    let id3_position_in_set_regex = Regex::new(r"(\d+)/(\d+)").unwrap();
    let disc_subtitle_regex = Regex::new(r"(?:Disc )?(\d+) ?(?:-|—|-) ?(.+)").unwrap();

    if let Some(captures) = id3_position_in_set_regex.captures(value) {
        if let Some(disc) = captures.get(1) {
            return Some(ParsedDiscNumber {
                disc: disc.as_str().parse().ok()?,
                disc_max: captures.get(2).and_then(|t| t.as_str().parse().ok()),
                disc_subtitle: None,
            });
        }
    } else if let Some(captures) = disc_subtitle_regex.captures(value)
        && let Some(disc) = captures.get(1)
    {
        return Some(ParsedDiscNumber {
            disc: disc.as_str().parse().ok()?,
            disc_max: None,
            disc_subtitle: captures.get(2).map(|s| s.as_str().to_string()),
        });
    }

    Some(ParsedDiscNumber {
        disc: value.parse().ok()?,
        disc_max: None,
        disc_subtitle: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Metadata, MetadataTag, ParsedReleaseDate, apply_tag, parse_release_date};
    use chrono::{NaiveTime, TimeZone, Timelike, Utc};

    #[test]
    fn genres_are_trimmed_and_deduplicated_case_insensitively() {
        let mut metadata = Metadata::default();

        for genre in [" Rock ", "rock", "", "Dream Pop", "DREAM POP", "Rock/Pop"] {
            apply_tag(MetadataTag::Genre(genre.to_string()), &mut metadata);
        }

        assert_eq!(
            metadata.genres.as_slice(),
            ["Rock", "Dream Pop", "Rock/Pop"]
        );
    }

    #[test]
    fn parses_year_only_release_dates() {
        assert_eq!(
            parse_release_date("1995"),
            Some(ParsedReleaseDate::Year(1995))
        );
    }

    #[test]
    fn parses_year_month_release_dates() {
        assert_eq!(
            parse_release_date("1995-06"),
            Some(ParsedReleaseDate::YearMonth(1995, 6))
        );
    }

    #[test]
    fn parses_full_release_dates() {
        assert_eq!(
            parse_release_date("1995-06-24"),
            Some(ParsedReleaseDate::FullDate(
                Utc.with_ymd_and_hms(1995, 6, 24, 0, 0, 0).single().unwrap(),
            ))
        );
    }

    #[test]
    fn rejects_invalid_partial_release_dates() {
        assert_eq!(parse_release_date("1995-13"), None);
    }

    #[test]
    fn rejects_malformed_release_dates() {
        assert_eq!(parse_release_date("not-a-date"), None);
    }

    #[test]
    fn generic_release_date_fallback_uses_utc_midnight() {
        let date = Utc.with_ymd_and_hms(2021, 5, 25, 0, 0, 0).single().unwrap();

        assert_eq!(
            parse_release_date("May 25, 2021"),
            Some(ParsedReleaseDate::FullDate(date))
        );
        assert_eq!(date.time(), NaiveTime::MIN);
        assert_eq!(date.time().nanosecond(), 0);
    }

    fn disc_number_parses(
        value: &str,
        e_disc: u64,
        e_disc_max: Option<u64>,
        e_disc_subtitle: Option<&str>,
    ) {
        assert_eq!(
            super::parse_disc_number(value),
            Some(super::ParsedDiscNumber {
                disc: e_disc,
                disc_max: e_disc_max,
                disc_subtitle: e_disc_subtitle.map(|s| s.to_string())
            })
        );
    }

    #[test]
    fn parse_disc_number_parses_id3_set() {
        disc_number_parses("0/1", 0, Some(1), None);
        disc_number_parses("1/12", 1, Some(12), None);
        disc_number_parses("2/12", 2, Some(12), None);
        disc_number_parses("3/12", 3, Some(12), None);
        disc_number_parses("9999/9999", 9999, Some(9999), None);
    }

    #[test]
    fn parse_disc_number_parses_disc_subtitles() {
        disc_number_parses("Disc 1 - Subtitle", 1, None, Some("Subtitle"));
        disc_number_parses("Disc 2 - Subtitle", 2, None, Some("Subtitle"));
        disc_number_parses("Disc 3 - Subtitle", 3, None, Some("Subtitle"));
        disc_number_parses("Disc 9999 - Subtitle", 9999, None, Some("Subtitle"));
        disc_number_parses("1 - Subtitle", 1, None, Some("Subtitle"));
        disc_number_parses("1-Subtitle", 1, None, Some("Subtitle"));
        disc_number_parses("1—Subtitle", 1, None, Some("Subtitle"));
        disc_number_parses("1-Subtitle", 1, None, Some("Subtitle"));
        disc_number_parses(
            "Disc 1 - My Very Cool and Unique Subtitle",
            1,
            None,
            Some("My Very Cool and Unique Subtitle"),
        );
    }

    #[test]
    fn parse_disc_number_parses_normal() {
        disc_number_parses("1", 1, None, None);
        disc_number_parses("2", 2, None, None);
        disc_number_parses("3", 3, None, None);
        disc_number_parses("9999", 9999, None, None);
    }

    #[test]
    fn repairs_gbk_that_was_read_as_latin1() {
        // 「天有情天有雨」的 GBK 字节被当成 latin1 展开后的样子
        let garbled: String = [
            0xCCu8, 0xEC, 0xD3, 0xD0, 0xC7, 0xE9, 0xCC, 0xEC, 0xD3, 0xD0, 0xD3, 0xEA,
        ]
        .into_iter()
        .map(|b| b as char)
        .collect();
        assert_eq!(super::repair_mojibake(garbled), "天有情天有雨");
    }

    #[test]
    fn repairs_gbk_that_carries_a_url_watermark() {
        // 老资源站打水印的标题，ASCII 网址不能把汉字占比拉低到门槛以下
        assert_eq!(
            super::repair_mojibake("ÅÓÁú-Á½Ö»ºûµû - www.6621.com".to_string()),
            "庞龙-两只蝴蝶 - www.6621.com"
        );
        assert_eq!(
            super::repair_mojibake("www.fydmc.com·ÉÑïDJÉè±¸Íø".to_string()),
            "www.fydmc.com飞扬DJ设备网"
        );
        assert_eq!(
            super::repair_mojibake("ÁïÁïµÄÇé¸è www.2651.cn".to_string()),
            "溜溜的情歌 www.2651.cn"
        );
        assert_eq!(
            super::repair_mojibake("2008Äê06ÔÂ·ÝÖÐÎÄÎèÇú".to_string()),
            "2008年06月份中文舞曲"
        );
    }

    #[test]
    fn repairs_big5_that_was_read_as_latin1() {
        // 台湾老 mp3：同一段字节 GBK 解出来是「禣ド睲」这种假中文，得回落到 Big5
        assert_eq!(super::repair_mojibake("¶O¥É²M".to_string()), "費玉清");
        assert_eq!(
            super::repair_mojibake("03 §A¬O§Ú¥Ã»·ªº¶m·T".to_string()),
            "03 你是我永遠的鄉愁"
        );
    }

    #[test]
    fn keeps_plain_ascii_and_chinese() {
        assert_eq!(super::repair_mojibake("Hello".to_string()), "Hello");
        assert_eq!(super::repair_mojibake("小幸运".to_string()), "小幸运");
    }

    #[test]
    fn keeps_short_accented_latin() {
        // 一两个重音字母是正常外文标签，不能动
        assert_eq!(
            super::repair_mojibake("Café del Mar".to_string()),
            "Café del Mar"
        );
    }
}
