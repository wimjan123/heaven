//! Opening and closing the card many times. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use ash::vk::Format;
use heaven_gpu::{Gpu, ImageKind, Reach};

/// Pictures that share memory held on to the card for ever, once they were let go of together with it.
#[test]
fn a_closed_card_gives_all_its_memory_back() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    const EACH: u64 = 128 << 20;
    let round = |early: bool| {
        let gpu = Gpu::new(None).unwrap();
        let kind = ImageKind::work(Format::R16G16B16A16_SFLOAT, 4096, 4096);
        let shared = gpu.alias_images("shared", &[(None, &[("one", kind)]), (None, &[("two", kind)])]).unwrap();
        let own = gpu.buffer("own", EACH, Reach::Card).unwrap();
        let took = gpu.memory();
        // One lets go before the card does, and one after it.
        if early {
            drop((shared, own));
            drop(gpu);
        } else {
            drop(gpu);
            drop((shared, own));
        }
        took
    };
    let first = round(true);
    let last = (0..5).map(|index| round(index % 2 == 0)).max().unwrap();
    assert!(first > EACH && last < first + EACH / 2, "first {} MB and later {} MB", first >> 20, last >> 20);
}
