//! Apple's published memory bandwidth for the chips Diescope has measured, which memory
//! traffic is a share of.

/// A chip and GPU core count with Apple's published memory bandwidth, GB/s.
struct Peak {
    chip: &'static str,
    cores: u32,
    gbs: f64,
}

// apple.com/newsroom: M4 Max 546 GB/s, M1 Ultra 800 GB/s
const PEAKS: &[Peak] = &[
    Peak {
        chip: "Apple M4 Max",
        cores: 40,
        gbs: 546.0,
    },
    Peak {
        chip: "Apple M1 Ultra",
        cores: 48,
        gbs: 800.0,
    },
];

/// Apple's published memory bandwidth, GB/s, for a chip and GPU core count in the table.
pub(crate) fn published_peak_gbs(chip: Option<&str>, cores: Option<u32>) -> Option<f64> {
    PEAKS
        .iter()
        .find(|p| Some(p.chip) == chip && Some(p.cores) == cores)
        .map(|p| p.gbs)
}
