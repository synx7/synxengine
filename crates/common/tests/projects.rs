//! Exercise the same project in every look at the high densities used on desktop monitors.
use synxengine_common::{
    config::{Fit, reel_path},
    project::{Image, Project},
    reel::Reel,
    style::{Look, Style},
};

#[test]
fn photo_looks_fit_the_player_and_loop_budget() {
    let photo = Image {
        width: 256,
        height: 128,
        rgb: (0..256 * 128).map(|i| [i as u8, (i >> 7) as u8, (i * 43) as u8]).collect(),
    };
    for look in Look::ALL {
        let project = Project {
            source: 3,
            motion: 3,
            image: Some(photo.clone()),
            style: Style { look, density: 300, ..Style::default() },
            ..Project::default()
        };
        let reel = project.render(2160, 3840, Fit::Fill, 15);
        assert!(reel.first.len() <= 165_000);
        assert!(reel.first.iter().any(|&i| reel.tiles[i as usize].glyph != 32));
        assert!(reel.deltas.len() < 3 * 1024 * 1024, "{look:?} used {} bytes", reel.deltas.len());
        assert_eq!(Reel::from_bytes(&reel.to_bytes()), Some(reel));
    }
}

#[test]
fn changing_library_style_reuses_only_project_cache() {
    let path = |id, look| reel_path(id, 1920, 1080, Fit::Auto, &Style { look, ..Style::default() }, 15);
    let id = "art-0000000000000001";
    assert_eq!(path(id, Look::Dots), path(id, Look::Binary));
    assert_ne!(path("matrix-rain", Look::Dots), path("matrix-rain", Look::Binary));
    assert_ne!(path(id, Look::Dots), path("art-0000000000000002", Look::Dots));
}
