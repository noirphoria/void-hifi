//! Built-in AutoEQ headphone, IEM, TWS, and gaming headset compensation database.
//!
//! All 10-band gain curves align directly to `crate::audio::eq::EQ_FREQS_HZ`:
//! `[31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]` Hz.

use crate::audio::eq::EQ_BANDS;

pub const AUTOEQ_CATEGORIES: &[&str] = &["Over-Ear", "IEM", "TWS", "Gaming"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoEqProfile {
    pub id: &'static str,
    pub brand: &'static str,
    pub model: &'static str,
    pub form_factor: &'static str,
    pub target: &'static str,
    pub gains_db: [f32; EQ_BANDS],
    pub recommended_preamp_db: f32,
}

/// Curated 10-band AutoEQ curves aligned to `[31, 62, 125, 250, 500, 1k, 2k, 4k, 8k, 16k]` Hz.
static AUTOEQ_PROFILES: &[AutoEqProfile] = &[
    // =========================================================================
    // OVER-EAR (includes open/closed/planar/ANC studio & audiophile + on-ear)
    // =========================================================================

    // --- Sennheiser ---
    AutoEqProfile {
        id: "sennheiser-hd-560s",
        brand: "Sennheiser",
        model: "HD 560S",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.2, 2.2, 0.4, -0.4, -0.2, 0.2, 0.6, -1.6, -0.8, 0.6],
        recommended_preamp_db: -4.4,
    },
    AutoEqProfile {
        id: "sennheiser-hd-600",
        brand: "Sennheiser",
        model: "HD 600",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [5.5, 3.6, 0.8, -0.6, -0.4, 0.0, -0.8, -1.6, 0.6, 1.8],
        recommended_preamp_db: -5.8,
    },
    AutoEqProfile {
        id: "sennheiser-hd-650",
        brand: "Sennheiser",
        model: "HD 650",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [5.2, 2.8, -0.5, -1.4, -0.5, 0.0, -0.5, 0.4, 1.4, 2.2],
        recommended_preamp_db: -5.5,
    },
    AutoEqProfile {
        id: "sennheiser-hd-6xx",
        brand: "Sennheiser",
        model: "HD 6XX",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [5.0, 2.6, -0.6, -1.5, -0.6, 0.0, -0.4, 0.5, 1.5, 2.0],
        recommended_preamp_db: -5.3,
    },
    AutoEqProfile {
        id: "sennheiser-hd-800-s",
        brand: "Sennheiser",
        model: "HD 800 S",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [5.8, 3.5, 0.4, -0.8, -0.4, 0.2, 2.4, 0.8, -3.4, 0.5],
        recommended_preamp_db: -6.0,
    },
    AutoEqProfile {
        id: "sennheiser-momentum-4",
        brand: "Sennheiser",
        model: "Momentum 4",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [-1.6, -2.8, -3.2, -2.0, 0.4, 0.6, 1.8, 2.4, -0.8, 1.4],
        recommended_preamp_db: -2.6,
    },
    // --- Beyerdynamic ---
    AutoEqProfile {
        id: "beyerdynamic-dt-770-pro-80",
        brand: "Beyerdynamic",
        model: "DT 770 Pro 80 Ohm",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [2.2, 1.0, -1.2, 1.6, 0.4, 0.0, 1.2, 2.6, -4.2, -1.0],
        recommended_preamp_db: -3.0,
    },
    AutoEqProfile {
        id: "beyerdynamic-dt-880-pro",
        brand: "Beyerdynamic",
        model: "DT 880 Pro",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [5.0, 2.8, 0.4, -0.6, -0.2, 0.2, 1.0, 0.4, -4.6, -0.8],
        recommended_preamp_db: -5.2,
    },
    AutoEqProfile {
        id: "beyerdynamic-dt-990-pro",
        brand: "Beyerdynamic",
        model: "DT 990 Pro",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.8, 1.8, -2.4, -2.2, 0.4, 0.6, 1.4, -0.8, -5.8, -1.8],
        recommended_preamp_db: -5.0,
    },
    AutoEqProfile {
        id: "beyerdynamic-dt-1990-pro",
        brand: "Beyerdynamic",
        model: "DT 1990 Pro",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.2, 2.0, -0.8, -1.0, 0.2, 0.4, 1.6, -0.4, -5.5, -1.2],
        recommended_preamp_db: -4.5,
    },
    // --- HiFiMAN ---
    AutoEqProfile {
        id: "hifiman-sundara",
        brand: "HiFiMAN",
        model: "Sundara",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [5.2, 3.2, 0.8, -0.4, -0.4, -0.2, 2.2, 0.6, -1.8, 0.4],
        recommended_preamp_db: -5.5,
    },
    AutoEqProfile {
        id: "hifiman-edition-xs",
        brand: "HiFiMAN",
        model: "Edition XS",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.4, 2.4, 0.6, -0.2, -0.4, 0.0, 2.5, 0.4, -1.6, -0.5],
        recommended_preamp_db: -4.8,
    },
    AutoEqProfile {
        id: "hifiman-arya-stealth",
        brand: "HiFiMAN",
        model: "Arya Stealth",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [3.8, 2.0, 0.4, -0.3, -0.2, 0.0, 2.0, 0.2, -2.0, -0.6],
        recommended_preamp_db: -4.0,
    },
    AutoEqProfile {
        id: "hifiman-ananda",
        brand: "HiFiMAN",
        model: "Ananda",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.0, 2.0, 0.4, -0.4, -0.2, 0.0, 2.2, 0.4, -2.2, -0.4],
        recommended_preamp_db: -4.2,
    },
    // --- Audio-Technica ---
    AutoEqProfile {
        id: "audio-technica-ath-m40x",
        brand: "Audio-Technica",
        model: "ATH-M40x",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [1.2, -0.4, -1.6, -0.8, 0.4, 0.4, 1.2, 0.6, -2.4, 1.2],
        recommended_preamp_db: -1.5,
    },
    AutoEqProfile {
        id: "audio-technica-ath-m50x",
        brand: "Audio-Technica",
        model: "ATH-M50x",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [1.8, -0.6, -2.4, -1.2, 0.8, 0.4, 0.6, -1.8, -0.8, 1.6],
        recommended_preamp_db: -2.0,
    },
    AutoEqProfile {
        id: "audio-technica-ath-r70x",
        brand: "Audio-Technica",
        model: "ATH-R70x",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.6, 2.2, -0.8, -1.2, -0.2, 0.2, 0.8, 1.2, 0.6, 1.8],
        recommended_preamp_db: -4.8,
    },
    // --- Sony ---
    AutoEqProfile {
        id: "sony-wh-1000xm3",
        brand: "Sony",
        model: "WH-1000XM3",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [-1.6, -3.8, -5.2, -3.6, 0.4, 1.2, 2.6, 4.2, 2.2, 3.0],
        recommended_preamp_db: -4.5,
    },
    AutoEqProfile {
        id: "sony-wh-1000xm4",
        brand: "Sony",
        model: "WH-1000XM4",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [-1.2, -3.4, -4.8, -3.2, 0.4, 1.2, 2.8, 3.6, 1.4, 2.5],
        recommended_preamp_db: -4.0,
    },
    AutoEqProfile {
        id: "sony-wh-1000xm5",
        brand: "Sony",
        model: "WH-1000XM5",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [-0.8, -2.6, -4.2, -2.8, 0.6, 1.0, 2.2, 3.2, 1.2, 2.2],
        recommended_preamp_db: -3.5,
    },
    AutoEqProfile {
        id: "sony-mdr-7506",
        brand: "Sony",
        model: "MDR-7506",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [3.6, 1.8, -0.6, -1.4, -0.4, 0.4, -1.8, -3.2, -2.6, 1.8],
        recommended_preamp_db: -3.8,
    },
    // --- Apple ---
    AutoEqProfile {
        id: "apple-airpods-max",
        brand: "Apple",
        model: "AirPods Max",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [0.6, -0.8, -1.2, -0.4, 0.4, 0.6, 1.4, 3.8, 2.2, 1.5],
        recommended_preamp_db: -4.0,
    },
    // --- Bose ---
    AutoEqProfile {
        id: "bose-quietcomfort-45",
        brand: "Bose",
        model: "QuietComfort 45",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [1.0, -0.4, -1.8, -1.0, 0.6, 0.4, 0.8, -1.4, -2.8, 0.6],
        recommended_preamp_db: -1.2,
    },
    AutoEqProfile {
        id: "bose-quietcomfort-ultra",
        brand: "Bose",
        model: "QuietComfort Ultra",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [-0.8, -2.0, -2.4, -1.2, 0.4, 0.6, 1.6, 2.0, -1.6, 1.2],
        recommended_preamp_db: -2.2,
    },
    AutoEqProfile {
        id: "bose-nc-700",
        brand: "Bose",
        model: "NC 700",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [1.4, 0.2, -1.2, -0.8, 0.4, 0.6, 1.0, 1.6, -1.4, 1.4],
        recommended_preamp_db: -1.8,
    },
    // --- Philips ---
    AutoEqProfile {
        id: "philips-shp9500",
        brand: "Philips",
        model: "SHP9500",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [6.2, 4.4, 1.6, 0.2, 0.0, 0.2, -0.4, -2.4, -2.6, 0.8],
        recommended_preamp_db: -6.5,
    },
    AutoEqProfile {
        id: "philips-fidelio-x2hr",
        brand: "Philips",
        model: "Fidelio X2HR",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.4, 1.4, -1.8, -1.4, 0.2, 0.4, 1.4, -0.6, -3.2, 0.8],
        recommended_preamp_db: -4.6,
    },
    // --- AKG ---
    AutoEqProfile {
        id: "akg-k371",
        brand: "AKG",
        model: "K371",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [0.4, -0.4, -0.2, 0.4, 0.2, 0.0, 0.4, 1.4, -0.6, 0.6],
        recommended_preamp_db: -1.6,
    },
    AutoEqProfile {
        id: "akg-k702",
        brand: "AKG",
        model: "K702",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [5.6, 3.6, 1.0, 0.0, -0.2, 0.2, -2.4, -0.6, -1.8, 1.2],
        recommended_preamp_db: -5.8,
    },
    // --- Focal ---
    AutoEqProfile {
        id: "focal-clear",
        brand: "Focal",
        model: "Clear",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [3.4, 1.6, -0.4, -0.8, 0.0, -0.6, 0.6, 1.2, -1.0, 1.6],
        recommended_preamp_db: -3.6,
    },
    AutoEqProfile {
        id: "focal-bathys",
        brand: "Focal",
        model: "Bathys",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [0.8, -0.6, -1.4, -0.8, 0.2, -0.6, 1.2, 1.8, -0.8, 1.4],
        recommended_preamp_db: -2.0,
    },
    // --- Koss ---
    AutoEqProfile {
        id: "koss-porta-pro",
        brand: "Koss",
        model: "Porta Pro",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [4.8, 1.0, -3.4, -3.2, -0.4, 0.6, 2.2, 3.4, 2.6, 2.8],
        recommended_preamp_db: -5.0,
    },
    AutoEqProfile {
        id: "koss-ksc75",
        brand: "Koss",
        model: "KSC75",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [6.0, 4.2, 0.8, -0.6, -0.4, -0.4, -1.2, -1.6, 0.4, 1.8],
        recommended_preamp_db: -6.2,
    },
    // --- Marshall ---
    AutoEqProfile {
        id: "marshall-major-iv",
        brand: "Marshall",
        model: "Major IV",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [0.6, -2.2, -4.4, -3.4, 0.6, 1.0, 2.4, 3.2, 1.2, 2.2],
        recommended_preamp_db: -3.5,
    },
    // --- Grado ---
    AutoEqProfile {
        id: "grado-sr60x",
        brand: "Grado",
        model: "SR60x",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [6.8, 4.6, 0.6, -0.8, -0.4, -0.2, -3.6, -2.8, -1.4, 1.4],
        recommended_preamp_db: -7.0,
    },
    // --- Meze ---
    AutoEqProfile {
        id: "meze-99-classics",
        brand: "Meze",
        model: "99 Classics",
        form_factor: "Over-Ear",
        target: "Harman Over-Ear 2018",
        gains_db: [-0.6, -3.2, -5.2, -4.0, -0.8, 0.8, 2.8, 2.4, -0.6, 1.6],
        recommended_preamp_db: -3.0,
    },

    // =========================================================================
    // IEM
    // =========================================================================

    // --- Moondrop ---
    AutoEqProfile {
        id: "moondrop-chu-2",
        brand: "Moondrop",
        model: "Chu II",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [1.2, 0.6, -0.8, -0.6, 0.4, 0.4, 0.6, -0.8, -1.2, 1.0],
        recommended_preamp_db: -1.5,
    },
    AutoEqProfile {
        id: "moondrop-aria",
        brand: "Moondrop",
        model: "Aria",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [1.4, 0.4, -1.0, -0.8, 0.4, 0.2, 0.4, -0.4, -0.8, 1.6],
        recommended_preamp_db: -1.8,
    },
    AutoEqProfile {
        id: "moondrop-blessing-3",
        brand: "Moondrop",
        model: "Blessing 3",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [2.6, 1.4, 0.2, 0.4, 0.2, 0.0, -0.6, -1.0, -0.4, 0.8],
        recommended_preamp_db: -2.8,
    },
    AutoEqProfile {
        id: "moondrop-variations",
        brand: "Moondrop",
        model: "Variations",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [-0.8, -0.4, 1.6, 1.2, 0.4, 0.0, -0.4, -0.8, -0.4, 0.4],
        recommended_preamp_db: -1.8,
    },
    AutoEqProfile {
        id: "moondrop-may",
        brand: "Moondrop",
        model: "May",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.8, 0.2, -0.6, -0.4, 0.2, 0.2, 0.6, -0.4, -1.0, 1.0],
        recommended_preamp_db: -1.2,
    },
    // --- Truthear ---
    AutoEqProfile {
        id: "truthear-hexa",
        brand: "Truthear",
        model: "Hexa",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [2.8, 1.8, 0.4, 0.0, 0.2, 0.2, 0.4, -0.6, -1.0, 0.8],
        recommended_preamp_db: -3.0,
    },
    AutoEqProfile {
        id: "truthear-zero-red",
        brand: "Truthear",
        model: "Zero:RED",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [1.6, 0.8, 0.2, 0.0, 0.2, 0.0, 0.4, 0.2, -0.6, 1.0],
        recommended_preamp_db: -1.8,
    },
    AutoEqProfile {
        id: "truthear-hola",
        brand: "Truthear",
        model: "Hola",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.6, -0.4, -1.0, -0.6, 0.2, 0.4, 0.8, 1.4, 1.0, 1.8],
        recommended_preamp_db: -2.0,
    },
    // --- 7Hz ---
    AutoEqProfile {
        id: "7hz-salnotes-zero",
        brand: "7Hz",
        model: "Salnotes Zero",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [2.4, 1.4, 0.4, 0.2, 0.2, 0.0, -0.4, -1.2, -1.4, 0.6],
        recommended_preamp_db: -2.6,
    },
    AutoEqProfile {
        id: "7hz-zero-2",
        brand: "7Hz",
        model: "Zero:2",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.4, -0.4, -0.8, -0.4, 0.2, 0.2, 0.6, 0.4, -0.8, 1.2],
        recommended_preamp_db: -1.4,
    },
    AutoEqProfile {
        id: "7hz-timeless",
        brand: "7Hz",
        model: "Timeless",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.6, -0.8, -1.4, -0.6, 0.4, 0.4, 0.6, -0.8, -1.6, 0.4],
        recommended_preamp_db: -1.0,
    },
    // --- KZ ---
    AutoEqProfile {
        id: "kz-zs10-pro",
        brand: "KZ",
        model: "ZS10 Pro",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [-0.6, -1.4, -1.8, -0.6, 0.8, 0.6, -0.8, -3.4, -3.8, 0.6],
        recommended_preamp_db: -1.0,
    },
    AutoEqProfile {
        id: "kz-zsn-pro-x",
        brand: "KZ",
        model: "ZSN Pro X",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [-0.8, -1.6, -2.0, -0.8, 1.0, 0.6, -1.8, -4.0, -4.2, 0.4],
        recommended_preamp_db: -1.2,
    },
    // --- Tangzu ---
    AutoEqProfile {
        id: "tangzu-waner-sg",
        brand: "Tangzu",
        model: "Wan'er S.G",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.8, 0.0, -0.8, -0.6, 0.2, 0.0, -0.4, 0.6, 0.8, 1.4],
        recommended_preamp_db: -1.6,
    },
    // --- Simgot ---
    AutoEqProfile {
        id: "simgot-ew200",
        brand: "Simgot",
        model: "EW200",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [1.0, 0.2, -0.6, -0.4, 0.4, 0.2, -0.6, -1.4, -1.6, 0.6],
        recommended_preamp_db: -1.2,
    },
    AutoEqProfile {
        id: "simgot-ea500-lm",
        brand: "Simgot",
        model: "EA500 LM",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.8, 0.0, -0.6, -0.4, 0.4, 0.2, -0.4, -1.2, -1.4, 0.8],
        recommended_preamp_db: -1.0,
    },
    // --- Kiwi Ears ---
    AutoEqProfile {
        id: "kiwi-ears-cadenza",
        brand: "Kiwi Ears",
        model: "Cadenza",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.4, -0.4, -1.0, -0.6, 0.2, 0.2, 0.4, 0.2, -0.8, 1.2],
        recommended_preamp_db: -1.4,
    },
    // --- Shure ---
    AutoEqProfile {
        id: "shure-se215",
        brand: "Shure",
        model: "SE215",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [1.4, -1.2, -3.2, -2.2, 0.2, 0.8, 2.2, 4.4, 4.8, 4.2],
        recommended_preamp_db: -5.2,
    },
    // --- Sennheiser IEM ---
    AutoEqProfile {
        id: "sennheiser-ie-200",
        brand: "Sennheiser",
        model: "IE 200",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [2.4, 1.6, -0.4, -0.8, 0.2, 0.6, 2.0, 1.8, -1.8, 0.4],
        recommended_preamp_db: -2.6,
    },
    AutoEqProfile {
        id: "sennheiser-ie-600",
        brand: "Sennheiser",
        model: "IE 600",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [0.6, -0.2, -0.6, 0.2, 0.4, 0.2, 0.8, -0.6, -2.4, -1.0],
        recommended_preamp_db: -1.0,
    },
    // --- Apple Wired ---
    AutoEqProfile {
        id: "apple-earpods",
        brand: "Apple",
        model: "EarPods",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [6.0, 4.2, 0.6, -1.8, -1.0, 0.4, 1.8, 2.2, 2.8, 3.5],
        recommended_preamp_db: -6.4,
    },
    // --- Etymotic ---
    AutoEqProfile {
        id: "etymotic-er2xr",
        brand: "Etymotic",
        model: "ER2XR",
        form_factor: "IEM",
        target: "Harman In-Ear 2019",
        gains_db: [3.4, 2.2, 0.6, -0.2, -0.2, 0.2, -1.8, 0.8, 1.6, 2.2],
        recommended_preamp_db: -3.6,
    },

    // =========================================================================
    // TWS
    // =========================================================================

    // --- Apple ---
    AutoEqProfile {
        id: "apple-airpods-pro-2",
        brand: "Apple",
        model: "AirPods Pro 2",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [1.0, 0.2, -1.4, -1.0, 0.2, 0.4, 1.2, 1.4, 1.8, 1.2],
        recommended_preamp_db: -2.0,
    },
    AutoEqProfile {
        id: "apple-airpods-3",
        brand: "Apple",
        model: "AirPods 3",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [5.4, 3.2, -0.4, -1.4, -0.4, 0.4, 1.6, 2.4, 2.0, 2.6],
        recommended_preamp_db: -5.6,
    },
    AutoEqProfile {
        id: "apple-airpods-4-anc",
        brand: "Apple",
        model: "AirPods 4 ANC",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [3.6, 1.6, -1.0, -1.2, -0.2, 0.4, 1.4, 2.2, 1.6, 2.2],
        recommended_preamp_db: -3.8,
    },
    // --- Samsung ---
    AutoEqProfile {
        id: "samsung-galaxy-buds2-pro",
        brand: "Samsung",
        model: "Galaxy Buds2 Pro",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [-0.4, -0.8, -1.0, -0.4, 0.2, 0.2, 0.4, -0.6, -1.8, 0.6],
        recommended_preamp_db: -0.8,
    },
    AutoEqProfile {
        id: "samsung-galaxy-buds3-pro",
        brand: "Samsung",
        model: "Galaxy Buds3 Pro",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [-0.8, -1.2, -1.0, -0.4, 0.2, 0.2, 0.6, -0.4, -1.6, 0.4],
        recommended_preamp_db: -0.8,
    },
    // --- Sony ---
    AutoEqProfile {
        id: "sony-wf-1000xm5",
        brand: "Sony",
        model: "WF-1000XM5",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [0.4, -1.4, -2.2, -1.2, 0.2, 0.6, 1.8, 2.4, 1.6, 2.0],
        recommended_preamp_db: -2.6,
    },
    // --- Nothing ---
    AutoEqProfile {
        id: "nothing-ear-2",
        brand: "Nothing",
        model: "Ear (2)",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [-0.6, -1.4, -2.0, -1.0, 0.4, 0.6, 1.0, -1.2, -2.2, 0.8],
        recommended_preamp_db: -1.2,
    },
    AutoEqProfile {
        id: "nothing-ear-2024",
        brand: "Nothing",
        model: "Ear (2024)",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [-1.0, -1.6, -1.8, -0.8, 0.4, 0.4, 1.2, 0.4, -1.4, 1.0],
        recommended_preamp_db: -1.4,
    },
    // --- Google ---
    AutoEqProfile {
        id: "google-pixel-buds-pro-2",
        brand: "Google",
        model: "Pixel Buds Pro 2",
        form_factor: "TWS",
        target: "Harman In-Ear 2019",
        gains_db: [0.2, -0.8, -1.2, -0.6, 0.2, 0.4, 1.2, 1.6, 0.8, 1.4],
        recommended_preamp_db: -1.8,
    },

    // =========================================================================
    // GAMING
    // =========================================================================

    // --- HyperX ---
    AutoEqProfile {
        id: "hyperx-cloud-ii",
        brand: "HyperX",
        model: "Cloud II",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [2.0, -0.6, -2.2, -0.8, 0.8, 0.6, 2.2, 3.0, -3.4, 1.2],
        recommended_preamp_db: -3.2,
    },
    AutoEqProfile {
        id: "hyperx-cloud-alpha",
        brand: "HyperX",
        model: "Cloud Alpha",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [1.2, -1.4, -2.8, -1.6, 0.6, 0.8, 2.0, 3.2, -2.2, 1.6],
        recommended_preamp_db: -3.4,
    },
    AutoEqProfile {
        id: "hyperx-cloud-iii",
        brand: "HyperX",
        model: "Cloud III",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [3.0, 1.2, -0.8, -0.6, 0.4, 0.2, 1.6, 1.8, -1.8, 1.4],
        recommended_preamp_db: -3.2,
    },
    // --- Logitech ---
    AutoEqProfile {
        id: "logitech-g-pro-x",
        brand: "Logitech",
        model: "G Pro X",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [1.6, -0.8, -2.6, -1.4, 0.6, 0.8, 2.4, 3.4, -1.8, 1.8],
        recommended_preamp_db: -3.6,
    },
    AutoEqProfile {
        id: "logitech-g-pro-x-2-lightspeed",
        brand: "Logitech",
        model: "G Pro X 2 Lightspeed",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [0.8, -1.4, -2.8, -1.6, 0.4, 0.6, 2.6, 3.6, -0.6, 2.0],
        recommended_preamp_db: -3.8,
    },
    // --- Razer ---
    AutoEqProfile {
        id: "razer-blackshark-v2",
        brand: "Razer",
        model: "BlackShark V2",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [0.4, -2.4, -4.2, -2.6, 0.6, 1.0, 2.8, 3.8, 1.4, 2.4],
        recommended_preamp_db: -4.0,
    },
    AutoEqProfile {
        id: "razer-barracuda-x",
        brand: "Razer",
        model: "Barracuda X",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [1.4, -0.8, -2.2, -1.2, 0.4, 0.6, 2.2, 2.8, -1.2, 1.6],
        recommended_preamp_db: -3.0,
    },
    // --- SteelSeries ---
    AutoEqProfile {
        id: "steelseries-arctis-nova-pro",
        brand: "SteelSeries",
        model: "Arctis Nova Pro",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [1.8, 0.2, -1.2, -0.8, 0.4, 0.2, 1.4, 2.2, -1.6, 1.2],
        recommended_preamp_db: -2.4,
    },
    AutoEqProfile {
        id: "steelseries-arctis-7",
        brand: "SteelSeries",
        model: "Arctis 7",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [3.2, 0.6, -1.8, -1.4, 0.4, 0.6, 2.0, 2.6, -1.4, 1.8],
        recommended_preamp_db: -3.4,
    },
    // --- Corsair ---
    AutoEqProfile {
        id: "corsair-hs80-rgb",
        brand: "Corsair",
        model: "HS80 RGB",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [1.0, -1.4, -3.0, -2.0, 0.4, 0.8, 2.4, 3.0, 0.6, 2.0],
        recommended_preamp_db: -3.2,
    },
    // --- Astro ---
    AutoEqProfile {
        id: "astro-a50",
        brand: "Astro",
        model: "A50",
        form_factor: "Gaming",
        target: "Harman Over-Ear 2018",
        gains_db: [-0.8, -3.0, -4.6, -2.8, 0.6, 1.0, 2.6, 3.6, 0.8, 2.2],
        recommended_preamp_db: -3.8,
    },
];

pub fn all_profiles() -> &'static [AutoEqProfile] {
    AUTOEQ_PROFILES
}

pub fn search_profiles_filtered(
    query: &str,
    category: Option<&str>,
) -> Vec<&'static AutoEqProfile> {
    let active_cat = category
        .map(str::trim)
        .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("all"));
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    AUTOEQ_PROFILES
        .iter()
        .filter(|p| {
            if let Some(cat) = active_cat {
                if !p.form_factor.eq_ignore_ascii_case(cat) {
                    return false;
                }
            }
            if tokens.is_empty() {
                return true;
            }
            let haystack = format!(
                "{} {} {} {} {}",
                p.id, p.brand, p.model, p.form_factor, p.target
            )
            .to_ascii_lowercase();
            tokens.iter().all(|tok| haystack.contains(tok.as_str()))
        })
        .collect()
}

pub fn search_profiles(query: &str) -> Vec<&'static AutoEqProfile> {
    search_profiles_filtered(query, None)
}

pub fn find_by_id(id: &str) -> Option<&'static AutoEqProfile> {
    let needle = id.trim();
    if needle.is_empty() {
        return None;
    }
    AUTOEQ_PROFILES
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::eq::compute_auto_preamp_db;
    use std::collections::HashSet;

    #[test]
    fn database_has_expected_coverage_and_valid_curves() {
        let profiles = all_profiles();
        assert!(
            profiles.len() >= 65,
            "expected at least 65 AutoEQ profiles, got {}",
            profiles.len()
        );

        let mut seen_ids = HashSet::new();
        let mut covered_categories = HashSet::new();
        for p in profiles {
            assert!(!p.id.is_empty());
            assert!(!p.brand.is_empty());
            assert!(!p.model.is_empty());
            assert!(
                AUTOEQ_CATEGORIES.contains(&p.form_factor),
                "unexpected form_factor '{}' in {}",
                p.form_factor,
                p.id
            );
            covered_categories.insert(p.form_factor);
            assert!(!p.target.is_empty());
            assert!(seen_ids.insert(p.id), "duplicate AutoEQ profile id: {}", p.id);

            for &g in &p.gains_db {
                assert!(g.is_finite(), "non-finite gain in {}", p.id);
                assert!(
                    (-12.0..=12.0).contains(&g),
                    "gain {g} out of [-12, 12] in {}",
                    p.id
                );
            }
            let min_headroom = compute_auto_preamp_db(&p.gains_db);
            assert!(
                p.recommended_preamp_db <= 0.0 && p.recommended_preamp_db <= min_headroom + 1e-4,
                "insufficient recommended_preamp_db {} (need <= {}) for {}",
                p.recommended_preamp_db,
                min_headroom,
                p.id
            );
        }

        for &cat in AUTOEQ_CATEGORIES {
            assert!(
                covered_categories.contains(cat),
                "AutoEQ category '{}' has no profiles",
                cat
            );
        }
    }

    #[test]
    fn search_and_lookup_work_across_brands_and_models() {
        assert_eq!(search_profiles("").len(), all_profiles().len());
        assert_eq!(search_profiles("   ").len(), all_profiles().len());
        assert_eq!(
            search_profiles_filtered("", None).len(),
            all_profiles().len()
        );
        assert_eq!(
            search_profiles_filtered("", Some("All")).len(),
            all_profiles().len()
        );

        let senn = search_profiles("sennheiser");
        assert!(senn.len() >= 7);

        let senn_iem = search_profiles_filtered("sennheiser", Some("IEM"));
        assert!(senn_iem.iter().any(|p| p.id == "sennheiser-ie-200"));
        assert!(senn_iem.iter().any(|p| p.id == "sennheiser-ie-600"));
        assert!(senn_iem.iter().all(|p| p.form_factor == "IEM"));

        let senn_over_ear = search_profiles_filtered("sennheiser", Some("Over-Ear"));
        assert!(senn_over_ear.iter().any(|p| p.id == "sennheiser-hd-560s"));
        assert!(senn_over_ear.iter().all(|p| p.form_factor == "Over-Ear"));

        let xm5 = search_profiles("sony xm5");
        assert!(xm5.iter().any(|p| p.id == "sony-wh-1000xm5"));
        assert!(xm5.iter().any(|p| p.id == "sony-wf-1000xm5"));

        let tws = search_profiles_filtered("", Some("TWS"));
        assert!(tws.len() >= 8);
        assert!(tws.iter().all(|p| p.form_factor == "TWS"));

        let gaming = search_profiles_filtered("", Some("Gaming"));
        assert!(gaming.len() >= 10);
        assert!(gaming.iter().all(|p| p.form_factor == "Gaming"));

        let iems = search_profiles("iem");
        assert!(iems.len() >= 20);

        assert!(search_profiles("nonexistent-headphone-xyz").is_empty());
        assert!(search_profiles_filtered("hd 600", Some("TWS")).is_empty());

        let hd600 = find_by_id("sennheiser-hd-600").expect("HD 600 profile");
        assert_eq!(hd600.brand, "Sennheiser");
        assert_eq!(hd600.model, "HD 600");
        assert!(find_by_id("SENNHEISER-HD-600").is_some());
        assert!(find_by_id("unknown-id").is_none());
    }
}
