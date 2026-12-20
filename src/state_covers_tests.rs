use super::{COVER_SIDE, MAX_COVERS, State};

fn png(width: u32, height: u32) -> Vec<u8> {
    hobel::FramePixels {
        width,
        height,
        scale: 1.0,
        rgba: vec![255; (width * height * 4) as usize].into(),
    }
    .to_png()
    .unwrap()
}

#[test]
fn large_artwork_decodes_as_a_thumbnail_with_a_bounded_source() {
    let mut state = State::default();
    state.store_cover("album".into(), png(2400, 2400));
    assert_eq!(state.covers[0].1.wait(), Ok([COVER_SIDE; 2]));
    assert_eq!(
        state.cover("album").unwrap().size(),
        (COVER_SIDE, COVER_SIDE)
    );

    state.store_cover("oversized".into(), png(8192, 1));
    assert!(state.covers[1].1.wait().is_err());
}

#[test]
fn visible_artwork_survives_eviction_until_the_next_frame() {
    let mut state = State::default();
    let bytes = png(8, 8);
    for i in 0..MAX_COVERS {
        state.store_cover(i.to_string(), bytes.clone());
    }
    state.begin_cover_frame();
    assert!(state.cover("0").is_some());
    state.store_cover("new".into(), bytes.clone());
    assert!(state.cover("0").is_some());
    assert!(!state.has_loaded_cover("1"));

    state.begin_cover_frame();
    state.store_cover("next".into(), bytes);
    assert!(!state.has_loaded_cover("0"));
}
