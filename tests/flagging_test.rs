use chrono::{Duration, TimeZone, Utc};
use fits_inspector_lib::flagging::{
    baseline_key, resolve_elongation, FlagLevel, FlagReport, Metric, UserLimits, CHECK_SIGMA, MIN_GROUP_SIZE,
};
use fits_inspector_lib::types::{BayerPattern, FileType, FrameMeta};
use std::path::{Path, PathBuf};

fn meta(name: &str, filter: &str, exposure: f64, fwhm: f64, stars: u32) -> FrameMeta {
    FrameMeta {
        path: PathBuf::from(name),
        object: Some("NGC7635".into()),
        filter: Some(filter.into()),
        exposure: Some(exposure),
        hfr: Some(fwhm * 0.5),
        median: Some(600.0),
        sky_background: Some(2400.0),
        snr: Some(0.18),
        star_count: Some(stars),
        fwhm: Some(fwhm),
        eccentricity: Some(0.2),
        eccentricity_contours: [Some(0.2), Some(0.2)],
        star_trails: false,
        date_obs: None,
        width: 100,
        height: 100,
        bayer_pattern: BayerPattern::None,
        instrument: None,
        file_type: FileType::Fits,
        bitpix: 16,
        is_color: false,
    }
}

/// 10 normal frames with small natural scatter.
fn normal_set(prefix: &str, filter: &str, exposure: f64) -> Vec<FrameMeta> {
    (0..10)
        .map(|i| {
            let jitter = (i as f64 - 4.5) * 0.01;
            meta(&format!("{}_{:02}.fits", prefix, i), filter, exposure, 3.4 + jitter, 2000 + i * 5)
        })
        .collect()
}

fn level(report: &FlagReport, name: &str) -> FlagLevel {
    report.level(Path::new(name))
}

#[test]
fn normal_frames_are_not_flagged() {
    let set = normal_set("B", "B", 120.0);
    let report = FlagReport::compute(&set, &UserLimits::default());
    for m in &set {
        assert_eq!(report.level(&m.path), FlagLevel::None, "{} should not be flagged", m.path.display());
    }
}

#[test]
fn far_off_metric_is_likely_bad_and_moderate_is_check() {
    let mut set = normal_set("B", "B", 120.0);
    set.push(meta("bloated.fits", "B", 120.0, 4.9, 2000)); // FWHM +44%: far beyond 3.5σ
    let report = FlagReport::compute(&set, &UserLimits::default());
    assert_eq!(level(&report, "bloated.fits"), FlagLevel::LikelyBad);
    let flag = report.flag(Path::new("bloated.fits"));
    assert_eq!(flag.deviations[0].metric, Metric::Fwhm);
    assert!(flag.reason_short().contains("FWHM +4"), "{}", flag.reason_short());

    // A moderate deviation between 2σ and 3.5σ is only "Check".
    let b = report.baseline(&set[0], Metric::Fwhm).unwrap();
    let moderate = b.median + (CHECK_SIGMA + 0.7) * b.sigma;
    let mut set2 = set.clone();
    set2.pop();
    set2.push(meta("soft.fits", "B", 120.0, moderate, 2000));
    let report2 = FlagReport::compute(&set2, &UserLimits::default());
    assert_eq!(level(&report2, "soft.fits"), FlagLevel::Check);
}

#[test]
fn two_moderate_metrics_make_likely_bad() {
    let set = normal_set("B", "B", 120.0);
    let report = FlagReport::compute(&set, &UserLimits::default());
    let bf = report.baseline(&set[0], Metric::Fwhm).unwrap();
    let bs = report.baseline(&set[0], Metric::Stars).unwrap();
    let fwhm = bf.median + 2.6 * bf.sigma;
    let stars = (bs.median - 2.6 * bs.sigma) as u32;

    let mut set2 = set.clone();
    set2.push(meta("both.fits", "B", 120.0, fwhm, stars));
    let report2 = FlagReport::compute(&set2, &UserLimits::default());
    assert_eq!(level(&report2, "both.fits"), FlagLevel::LikelyBad);
    assert_eq!(report2.flag(Path::new("both.fits")).deviations.len(), 2);
}

#[test]
fn snr_alone_is_at_most_check_but_counts_with_another_metric() {
    let set = normal_set("B", "B", 120.0);
    let mut weak = meta("weak.fits", "B", 120.0, 3.4, 2000);
    weak.snr = Some(0.05); // far below 3.5σ
    let mut set2 = set.clone();
    set2.push(weak.clone());
    let report = FlagReport::compute(&set2, &UserLimits::default());
    assert_eq!(level(&report, "weak.fits"), FlagLevel::Check);

    let bf = report.baseline(&set[0], Metric::Fwhm).unwrap();
    weak.path = PathBuf::from("weak_soft.fits");
    weak.fwhm = Some(bf.median + 2.6 * bf.sigma);
    let mut set3 = set.clone();
    set3.push(weak);
    let report = FlagReport::compute(&set3, &UserLimits::default());
    assert_eq!(level(&report, "weak_soft.fits"), FlagLevel::LikelyBad);
}

#[test]
fn only_bad_direction_counts() {
    let mut set = normal_set("B", "B", 120.0);
    // Unusually sharp stars and many more stars than normal: good, never flagged.
    set.push(meta("great.fits", "B", 120.0, 2.2, 3500));
    let report = FlagReport::compute(&set, &UserLimits::default());
    assert_eq!(level(&report, "great.fits"), FlagLevel::None);
}

#[test]
fn baseline_is_filter_and_exposure_across_sessions() {
    // Same filter, different exposure: a 300 s frame is not compared with 120 s frames.
    let mut set = normal_set("B", "B", 120.0);
    let mut long = normal_set("B300", "B", 300.0);
    for m in &mut long {
        m.star_count = Some(4000);
    }
    set.extend(long);
    let report = FlagReport::compute(&set, &UserLimits::default());
    assert!(set.iter().all(|m| report.level(&m.path) == FlagLevel::None));

    // Different filters with very different star counts are not mixed either (old LRGB scenario).
    let mut lrgb = normal_set("L", "L", 120.0);
    for m in &mut lrgb {
        m.star_count = Some(6000);
    }
    let mut cloud = meta("L_cloud.fits", "L", 120.0, 3.4, 3200);
    cloud.star_count = Some(3200); // still more than any B frame
    lrgb.push(cloud);
    lrgb.extend(normal_set("B", "B", 120.0));
    let report = FlagReport::compute(&lrgb, &UserLimits::default());
    assert_eq!(level(&report, "L_cloud.fits"), FlagLevel::LikelyBad);
    assert_eq!(level(&report, "B_00.fits"), FlagLevel::None);

    // Sessions do not split the baseline (ADR-0001): only filter + exposure matter.
    let t0 = Utc.with_ymd_and_hms(2026, 11, 20, 21, 0, 0).unwrap();
    let mut a = normal_set("N1", "B", 120.0);
    let mut b = normal_set("N2", "B", 120.0);
    for (i, m) in a.iter_mut().enumerate() {
        m.date_obs = Some(t0 + Duration::minutes(i as i64 * 3));
    }
    for (i, m) in b.iter_mut().enumerate() {
        m.date_obs = Some(t0 + Duration::days(1) + Duration::minutes(i as i64 * 3));
    }
    assert_eq!(baseline_key(&a[0]), baseline_key(&b[0]));
}

#[test]
fn small_groups_are_never_auto_flagged() {
    let mut set: Vec<FrameMeta> = normal_set("B", "B", 120.0).into_iter().take(MIN_GROUP_SIZE - 2).collect();
    set.push(meta("bloated.fits", "B", 120.0, 6.0, 500));
    let report = FlagReport::compute(&set, &UserLimits::default());
    assert_eq!(level(&report, "bloated.fits"), FlagLevel::None);
}

#[test]
fn user_limit_replaces_auto_rule() {
    let mut set = normal_set("B", "B", 120.0);
    set.push(meta("bloated.fits", "B", 120.0, 4.9, 2000));
    set.push(meta("slightly.fits", "B", 120.0, 3.6, 2000));

    let mut limits = UserLimits::default();
    // A generous limit: the auto-bad frame is now fine on FWHM.
    limits.set("B", Metric::Fwhm, 5.0);
    let report = FlagReport::compute(&set, &limits);
    assert_eq!(level(&report, "bloated.fits"), FlagLevel::None);

    // A strict limit: everything beyond it is Likely bad, flagged by the user limit.
    limits.set("B", Metric::Fwhm, 3.5);
    let report = FlagReport::compute(&set, &limits);
    assert_eq!(level(&report, "slightly.fits"), FlagLevel::LikelyBad);
    assert!(report.flag(Path::new("slightly.fits")).deviations[0].by_user_limit);

    // Limits are per filter.
    let mut other = normal_set("R", "R", 120.0);
    other.push(meta("R_soft.fits", "R", 120.0, 3.6, 2000));
    let report = FlagReport::compute(&other, &limits);
    assert_ne!(level(&report, "R_soft.fits"), FlagLevel::LikelyBad);
}

#[test]
fn elongation_is_judged_on_a_fixed_scale() {
    // A single frame is enough, and a uniformly elongated series is flagged as a whole.
    for (e, expected) in [(0.34, FlagLevel::None), (0.35, FlagLevel::Check), (0.49, FlagLevel::Check), (0.50, FlagLevel::LikelyBad)] {
        let mut single = meta("one.fits", "B", 120.0, 3.4, 2000);
        single.eccentricity = Some(e);
        let report = FlagReport::compute([&single], &UserLimits::default());
        assert_eq!(level(&report, "one.fits"), expected, "elongation {}", e);

        let mut set = normal_set("B", "B", 120.0);
        set.iter_mut().for_each(|m| m.eccentricity = Some(e));
        let report = FlagReport::compute(&set, &UserLimits::default());
        assert!(set.iter().all(|m| report.level(&m.path) == expected), "series with elongation {}", e);
    }

    // An outlier below the limit is fine; a user limit still wins.
    let mut set = normal_set("B", "B", 120.0);
    set[0].eccentricity = Some(0.33);
    set[1].eccentricity = Some(0.6);
    let mut limits = UserLimits::default();
    limits.set("B", Metric::Eccentricity, 0.7);
    assert_eq!(FlagReport::compute(&set, &UserLimits::default()).level(&set[0].path), FlagLevel::None);
    assert_eq!(FlagReport::compute(&set, &limits).level(&set[1].path), FlagLevel::None);
}

#[test]
fn faint_contour_is_used_only_for_a_whole_series() {
    let resolve = |contours: &[[Option<f64>; 2]]| {
        let mut metas: std::collections::HashMap<PathBuf, FrameMeta> = contours
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut m = meta(&format!("{}.fits", i), "B", 120.0, 3.4, 2000);
                m.eccentricity_contours = *c;
                (m.path.clone(), m)
            })
            .collect();
        // A normal series of another filter must not influence the decision.
        let other = meta("R.fits", "R", 120.0, 3.4, 2000);
        metas.insert(other.path.clone(), other);
        resolve_elongation(&mut metas);
        metas
    };

    // One frame is measurable at 5 %: the other one gets no value and is flagged.
    let mixed = resolve(&[[Some(0.3), Some(0.2)], [None, Some(0.25)]]);
    assert_eq!(mixed[Path::new("0.fits")].eccentricity, Some(0.3));
    assert_eq!(mixed[Path::new("1.fits")].eccentricity, None);
    let report = FlagReport::compute(mixed.values(), &UserLimits::default());
    assert_eq!(level(&report, "0.fits"), FlagLevel::None);
    assert_eq!(level(&report, "1.fits"), FlagLevel::Check);
    assert_eq!(report.flag(Path::new("1.fits")).deviations[0].value, None);

    // No frame is measurable at 5 %: the whole series uses 10 %.
    let faint = resolve(&[[None, Some(0.2)], [None, Some(0.25)]]);
    assert_eq!(faint[Path::new("0.fits")].eccentricity, Some(0.2));
    assert_eq!(faint[Path::new("1.fits")].eccentricity, Some(0.25));
}

#[test]
fn quality_orders_frames_by_badness() {
    let mut set = normal_set("B", "B", 120.0);
    set.push(meta("bloated.fits", "B", 120.0, 4.9, 2000));
    let report = FlagReport::compute(&set, &UserLimits::default());
    let good = report.flag(&set[0].path).quality();
    let bad = report.flag(Path::new("bloated.fits")).quality();
    assert!(good > 0.6 && bad < 0.35 && good > bad, "good={} bad={}", good, bad);
}
