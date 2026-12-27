//! What happens on a card that has less than this one. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use heaven_gpu::{Gpu, NO_CARD, dlss::Dlss};

/// One test, because both parts change the same variable of the whole program.
#[test]
fn a_card_with_less_is_told_apart_from_one_that_cannot_do_it() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    // SAFETY: nothing else runs in this program.
    unsafe { std::env::set_var("HEAVEN_WITHOUT", "VK_KHR_ray_query") };
    let why = format!("{:#}", Gpu::new(None).err().expect("a card without rays is refused"));
    assert!(why.starts_with(NO_CARD) && why.contains("has no ray tracing (VK_KHR_ray_query)"), "{why}");

    // What the shaders do with the one table of pictures, and what they write.
    // SAFETY: as above.
    unsafe { std::env::set_var("HEAVEN_WITHOUT", "shader_sampled_image_array_dynamic,shader_storage_image_array_dynamic,R16G16_SFLOAT") };
    let why = format!("{:#}", Gpu::new(None).err().expect("a card is asked for all of it"));
    assert!(
        ["shader sampled image array dynamic indexing", "shader storage image array dynamic indexing", "pictures of R16G16_SFLOAT to write"]
            .iter()
            .all(|it| why.contains(it)),
        "{why}"
    );

    // SAFETY: as above.
    unsafe { std::env::set_var("HEAVEN_WITHOUT", "VK_NV") };
    let gpu = Gpu::new(None).expect("nothing of NVIDIA is needed to start");
    assert!(Dlss::new(&gpu).is_err(), "and then there is no network");
}
