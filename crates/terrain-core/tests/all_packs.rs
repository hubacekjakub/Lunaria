use std::path::Path;

use astro_core::GeoPoint;
use terrain_core::{compute_horizon_pyramid, walk_mask, HorizonConfig, LocalityPack};

struct ExpectedLandmark {
    id: &'static str,
    min_ground_m: f32,
    max_ground_m: f32,
}

struct ExpectedPack {
    slug: &'static str,
    landmarks: &'static [ExpectedLandmark],
    min_water_cells: usize,
}

const EXPECTED_PACKS: &[ExpectedPack] = &[
    ExpectedPack {
        slug: "palava",
        landmarks: &[
            ExpectedLandmark { id: "devicky", min_ground_m: 400.0, max_ground_m: 445.0 },
            ExpectedLandmark { id: "devin", min_ground_m: 535.0, max_ground_m: 560.0 },
        ],
        min_water_cells: 1000,
    },
    ExpectedPack {
        slug: "prague",
        landmarks: &[
            ExpectedLandmark { id: "vysehrad", min_ground_m: 205.0, max_ground_m: 250.0 },
            ExpectedLandmark { id: "hradcany", min_ground_m: 240.0, max_ground_m: 280.0 },
        ],
        min_water_cells: 1000,
    },
    ExpectedPack {
        slug: "trosky",
        landmarks: &[
            ExpectedLandmark { id: "trosky", min_ground_m: 440.0, max_ground_m: 515.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "landstejn",
        landmarks: &[
            ExpectedLandmark { id: "landstejn", min_ground_m: 630.0, max_ground_m: 670.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "jested",
        landmarks: &[
            ExpectedLandmark { id: "jested", min_ground_m: 980.0, max_ground_m: 1030.0 },
        ],
        min_water_cells: 10,
    },
    ExpectedPack {
        slug: "karlstejn",
        landmarks: &[
            ExpectedLandmark { id: "karlstejn", min_ground_m: 260.0, max_ground_m: 345.0 },
        ],
        min_water_cells: 100,
    },
    ExpectedPack {
        slug: "bezdez",
        landmarks: &[
            ExpectedLandmark { id: "bezdez", min_ground_m: 560.0, max_ground_m: 625.0 },
            ExpectedLandmark { id: "maly_bezdez", min_ground_m: 515.0, max_ground_m: 590.0 },
        ],
        min_water_cells: 20,
    },
    ExpectedPack {
        slug: "brno",
        landmarks: &[
            ExpectedLandmark { id: "petrov", min_ground_m: 215.0, max_ground_m: 265.0 },
            ExpectedLandmark { id: "spilberk", min_ground_m: 255.0, max_ground_m: 305.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "snezka",
        landmarks: &[
            ExpectedLandmark { id: "snezka", min_ground_m: 1580.0, max_ground_m: 1625.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "praded",
        landmarks: &[
            ExpectedLandmark { id: "praded", min_ground_m: 1470.0, max_ground_m: 1515.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "lysahora",
        landmarks: &[
            ExpectedLandmark { id: "lysahora", min_ground_m: 1300.0, max_ground_m: 1345.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "radhost",
        landmarks: &[
            ExpectedLandmark { id: "radhost", min_ground_m: 1105.0, max_ground_m: 1150.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "rip",
        landmarks: &[
            ExpectedLandmark { id: "rip", min_ground_m: 435.0, max_ground_m: 480.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "hazmburk",
        landmarks: &[
            ExpectedLandmark { id: "hazmburk", min_ground_m: 395.0, max_ground_m: 440.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "milesovka",
        landmarks: &[
            ExpectedLandmark { id: "milesovka", min_ground_m: 810.0, max_ground_m: 855.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "kuneticka",
        landmarks: &[
            ExpectedLandmark { id: "kuneticka", min_ground_m: 290.0, max_ground_m: 335.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "hluboka",
        landmarks: &[
            ExpectedLandmark { id: "hluboka", min_ground_m: 410.0, max_ground_m: 460.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "krumlov",
        landmarks: &[
            ExpectedLandmark { id: "krumlov", min_ground_m: 480.0, max_ground_m: 530.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "pernstyn",
        landmarks: &[
            ExpectedLandmark { id: "pernstyn", min_ground_m: 405.0, max_ground_m: 455.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "bouzov",
        landmarks: &[
            ExpectedLandmark { id: "bouzov", min_ground_m: 355.0, max_ground_m: 435.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "buchlov",
        landmarks: &[
            ExpectedLandmark { id: "buchlov", min_ground_m: 495.0, max_ground_m: 545.0 },
        ],
        min_water_cells: 50,
    },
    ExpectedPack {
        slug: "sovinec",
        landmarks: &[
            ExpectedLandmark { id: "sovinec", min_ground_m: 475.0, max_ground_m: 525.0 },
        ],
        min_water_cells: 50,
    },
];

#[test]
fn all_committed_locality_packs_pass_integrity_and_horizon_smoke_checks() {
    for exp in EXPECTED_PACKS {
        let path_str = format!("../../web/public/packs/{}.v1.lpk", exp.slug);
        let path = Path::new(&path_str);
        if !path.exists() {
            eprintln!("{} not present; skipping.", path_str);
            continue;
        }

        let bytes = std::fs::read(path).expect("read .lpk");
        let pack = LocalityPack::from_bytes(&bytes).expect("decode .lpk");
        assert_eq!(pack.slug, exp.slug);
        assert!(pack.outer.is_some(), "{} should include outer horizon ring", exp.slug);

        // Zero canopy over every WATER cell (prevents photogrammetric correlation spikes).
        let mut water_cells = 0usize;
        for (&m, &c) in pack
            .inner
            .walk_mask
            .iter()
            .zip(pack.inner.canopy_m.iter())
        {
            if (m & walk_mask::WATER) != 0 {
                water_cells += 1;
                assert_eq!(
                    c, 0.0,
                    "{}: WATER cell had non-zero canopy height {c}",
                    exp.slug
                );
            }
        }
        assert!(
            water_cells >= exp.min_water_cells,
            "{}: expected >= {} water cells, got {water_cells}",
            exp.slug,
            exp.min_water_cells
        );

        for lm_exp in exp.landmarks {
            let lm = pack
                .metadata
                .landmarks
                .iter()
                .find(|l| l.id == lm_exp.id)
                .unwrap_or_else(|| panic!("{}: missing landmark {}", exp.slug, lm_exp.id));
            let enu = pack.origin.geodetic_to_enu(GeoPoint {
                lat_deg: lm.lat_deg,
                lon_deg: lm.lon_deg,
                elev_ellipsoidal_m: pack.origin.elev_ellipsoidal_m(),
            });
            let gz = pack
                .sample_ground_z(enu.east_m as f32, enu.north_m as f32)
                .unwrap_or_else(|| panic!("{}/{}: missing ground_z", exp.slug, lm_exp.id));
            assert!(
                (lm_exp.min_ground_m..=lm_exp.max_ground_m).contains(&gz),
                "{}/{}: ground_z={gz:.2}m outside expected [{:.0}, {:.0}]m",
                exp.slug,
                lm_exp.id,
                lm_exp.min_ground_m,
                lm_exp.max_ground_m
            );

            let prof = compute_horizon_pyramid(
                &pack,
                enu.east_m as f32,
                enu.north_m as f32,
                HorizonConfig {
                    bins: 36,
                    refraction_k: 0.13,
                    eye_height_m: 1.7,
                    include_canopy: true,
                    max_range_m: 40_000.0,
                },
            );
            assert_eq!(prof.elevations_rad.len(), 36);
            assert!(
                prof.elevations_rad.iter().all(|v| v.is_finite()),
                "{}/{}: non-finite horizon elevation",
                exp.slug,
                lm_exp.id
            );
        }
    }
}
