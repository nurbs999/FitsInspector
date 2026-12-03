use fits_inspector_lib::cosmetic::correct_plane;
use fits_inspector_lib::types::BayerPattern;

#[test]
fn test_permanent_cosmetic_hot_pixel_removal() {
    let width = 64;
    let height = 64;
    let num_pixels = (width * height) as usize;

    // Background sky signal of 0.02 (~1300 ADU)
    let mut light = vec![0.02; num_pixels];

    // Saturated hot pixel at (16, 16) - typical thermal defect in light subframe
    let hot_idx = (16 * width + 16) as usize;
    light[hot_idx] = 0.95;

    let calibrated = correct_plane(&light, width, height, BayerPattern::RGGB);

    // The thermal hot pixel must always be removed dynamically by CosmeticCorrection
    assert!(
        calibrated[hot_idx] < 0.05,
        "Dynamic hot pixel was not removed! Got value: {}",
        calibrated[hot_idx]
    );
}

#[test]
fn test_star_preservation_during_hot_pixel_inpainting() {
    let width = 64;
    let height = 64;
    let num_pixels = (width * height) as usize;

    let mut light = vec![0.01; num_pixels];

    // Synthetic star centered at (32, 32) with Gaussian PSF (FWHM ~ 3 px)
    let star_x = 32.0f32;
    let star_y = 32.0f32;
    let sigma = 1.3f32;
    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 - star_x;
            let dy = y as f32 - star_y;
            let r2 = dx * dx + dy * dy;
            let val = 0.01 + 0.80 * (-r2 / (2.0 * sigma * sigma)).exp();
            light[(y * width + x) as usize] = val;
        }
    }

    let star_peak_idx = (32 * width + 32) as usize;
    let orig_peak = light[star_peak_idx];

    let calibrated = correct_plane(&light, width, height, BayerPattern::RGGB);

    // A real star must NOT be destroyed by cosmetic correction
    assert!(
        (calibrated[star_peak_idx] - orig_peak).abs() < 0.05,
        "Star peak was destroyed by cosmetic inpainting! Original={}, Calibrated={}",
        orig_peak,
        calibrated[star_peak_idx]
    );
}

#[test]
fn test_dynamic_cosmetic_dead_pixel_removal() {
    let width = 64;
    let height = 64;
    let num_pixels = (width * height) as usize;

    // Normal sky background
    let mut light = vec![0.03; num_pixels];

    // Dead pixel stuck at 0.0 at (20, 20)
    let dead_idx = (20 * width + 20) as usize;
    light[dead_idx] = 0.0001;

    let calibrated = correct_plane(&light, width, height, BayerPattern::RGGB);

    // Dead pixel must be inpainted to local neighborhood (~0.03)
    assert!(
        (calibrated[dead_idx] - 0.03).abs() < 0.005,
        "Dead pixel was not inpainted! Value={}",
        calibrated[dead_idx]
    );
}
