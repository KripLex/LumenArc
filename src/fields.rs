//! Pure conversions shared by the form, the time picker and paste handling.
pub fn clock(minutes: i32) -> jiff::civil::Time {
    let normalized = minutes.rem_euclid(1440);
    jiff::civil::Time::new((normalized / 60) as i8, (normalized % 60) as i8, 0, 0)
        .unwrap_or_default()
}
pub fn minutes(time: jiff::civil::Time) -> i32 {
    i32::from(time.hour()) * 60 + i32::from(time.minute())
}

pub fn coordinate(value: &str, axis: usize) -> Result<f64, &'static str> {
    let text = value
        .trim()
        .trim_end_matches('°')
        .trim()
        .replace(['−', '－'], "-")
        .replace('．', ".");
    if text.is_empty() {
        return Err("请输入数值");
    }
    if !text
        .bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+'))
    {
        return Err("请使用十进制度数");
    }
    let n = text.parse::<f64>().map_err(|_| "请检查数字和小数点")?;
    if n.abs() > [90., 180.][axis] {
        return Err(["纬度范围为 −90 到 90", "经度范围为 −180 到 180"][axis]);
    }
    Ok(n)
}
pub fn pair(text: &str) -> Option<[String; 2]> {
    let normalized = text.trim().replace(['，', '、', ';', '；'], ",");
    let mut pieces = if normalized.contains(',') {
        normalized.split(',').map(str::trim).collect::<Vec<_>>()
    } else {
        normalized.split_whitespace().collect()
    };
    if pieces.len() != 2 {
        return None;
    }
    let b = pieces.pop()?;
    let a = pieces.pop()?;
    Some([
        coordinate(a, 0).ok()?.to_string(),
        coordinate(b, 1).ok()?.to_string(),
    ])
}
pub fn offset(value: &str) -> Option<i32> {
    value
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|v| (-120..=120).contains(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_minutes_round_trip() {
        for i in 0..1440 {
            assert_eq!(minutes(clock(i)), i)
        }
    }
    #[test]
    fn geographic_ranges() {
        for (axis, m) in [90, 180].into_iter().enumerate() {
            for sign in [-1, 1] {
                let v = m * sign;
                assert_eq!(coordinate(&v.to_string(), axis), Ok(v as f64));
                assert!(coordinate(&format!("{v}.01"), axis).is_err())
            }
        }
        for bad in ["", "−", "..2", "1.2.3", "NaN", "1e1", "-+1", "0x10", "inf"] {
            assert!(coordinate(bad, 0).is_err())
        }
    }
    #[test]
    fn paired_paste() {
        for text in [
            " -33.87 , 151.21 ",
            "−33．87°，151.21°",
            "-33.87\t151.21",
            "-33.87\n151.21",
        ] {
            assert_eq!(pair(text), Some(["-33.87".into(), "151.21".into()]));
        }
        for bad in ["1,", "1,2,3", "91,20", "1,-181", "12.34", "1,,2"] {
            assert!(pair(bad).is_none())
        }
    }
    #[test]
    fn solar_limits() {
        for s in ["-120", "+120", "0"] {
            assert!(offset(s).is_some())
        }
        for s in ["121", "-121", "", "1.5", "-"] {
            assert!(offset(s).is_none())
        }
    }
}
