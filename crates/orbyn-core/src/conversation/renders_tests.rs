use super::{
    MAX_RENDER_HTML_BYTES, MAX_RENDER_IMAGE_BYTES, MAX_RENDER_IMAGES, MAX_RENDERS_PER_THREAD,
    embed_images, evict_renders, html_too_large, image_srcs, image_too_large,
};

#[test]
fn the_caps_are_exact() {
    assert!(!html_too_large(MAX_RENDER_HTML_BYTES as usize));
    assert!(html_too_large(MAX_RENDER_HTML_BYTES as usize + 1));
    assert!(!image_too_large(MAX_RENDER_IMAGE_BYTES));
    assert!(image_too_large(MAX_RENDER_IMAGE_BYTES + 1));
    assert_eq!(MAX_RENDER_IMAGES, 32);
    assert_eq!(MAX_RENDERS_PER_THREAD, 20);
}

#[test]
fn the_oldest_render_folder_is_the_one_evicted() {
    let tmp = crate::testing::TempDir::new();
    let dir = tmp.path();
    for name in ["a", "b", "c"] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    std::fs::write(dir.join("stray.txt"), "not a render").unwrap();
    evict_renders(dir, 2);
    // "a" was made first, and the name breaks a tie when the clock is coarse.
    assert!(!dir.join("a").exists());
    assert!(dir.join("b").exists());
    assert!(dir.join("c").exists());
    assert!(dir.join("stray.txt").exists());
}

#[test]
fn image_srcs_skips_nested_img_text_inside_attributes_without_overlapping_spans() {
    let in_alt = r#"<img alt="<img src='a.png'>" src="b.png">"#;
    let found = image_srcs(in_alt);
    let values: Vec<&str> = found.iter().map(|it| it.src.as_str()).collect();
    assert_eq!(values, ["b.png"]);

    let in_src = r#"<img src="<img src=a.png>">"#;
    let found = image_srcs(in_src);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].src, "<img src=a.png>");
    let (rewritten, count) = embed_images(in_src, &mut |_| Some("data:image/png;base64,AA".into()));
    assert_eq!(count, 1);
    assert_eq!(rewritten, r#"<img src="data:image/png;base64,AA">"#);

    let in_other_tag = r#"<div title="<img src='fake.png'>"><img src="real.png"></div>"#;
    let found = image_srcs(in_other_tag);
    let values: Vec<&str> = found.iter().map(|it| it.src.as_str()).collect();
    assert_eq!(values, ["real.png"]);
}
