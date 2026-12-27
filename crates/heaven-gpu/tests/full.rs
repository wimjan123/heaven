//! A card without room. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use ash::vk::Format;
use heaven_gpu::{Gpu, ImageKind, Reach};

fn card() -> Option<Gpu> {
    std::env::var_os("HEAVEN_NO_CARD").is_none().then(|| Gpu::new(None).unwrap())
}

/// Another thread gives large things back, and whoever waited for the card counts on that memory. After a cut it is asked for at once.
#[test]
fn an_idle_card_has_its_memory_back() {
    let Some(gpu) = card() else { return };
    let before = gpu.memory();
    for _ in 0..5 {
        let some: Vec<_> = (0..400).map(|_| gpu.buffer("own", 1 << 20, Reach::Card).unwrap()).collect();
        assert!(gpu.memory() >= before + (400 << 20) && gpu.holding().1 >= 400, "each has memory of its own");
        drop(some);
        gpu.idle();
        let (left, alone) = (gpu.memory().saturating_sub(before) >> 20, gpu.holding().1);
        assert!(left < 16 && alone < 16, "{left} MB and {alone} things are not back yet");
    }
}

/// Whoever was refused asks again later, so nothing may stay behind each time.
#[test]
fn a_refusal_leaves_nothing_behind() {
    let Some(gpu) = card() else { return };
    let large = ImageKind::work(Format::R16G16B16A16_SFLOAT, 4096, 4096);
    let shared = [(None, &[("one", large), ("two", large)][..]), (None, &[("three", large)][..])];
    // What everything is made with the first time stays.
    drop((gpu.buffer("own", 1 << 20, Reach::Card).unwrap(), gpu.blank("large", large).unwrap(), gpu.alias_images("shared", &shared).unwrap()));
    gpu.idle();
    let (before, memory, refused) = (gpu.holding(), gpu.memory(), gpu.refused());
    gpu.limit(1 << 20);
    for _ in 0..20 {
        assert!(gpu.buffer("own", 64 << 20, Reach::Card).is_err());
        assert!(gpu.blank("large", large).is_err());
        assert!(gpu.alias_images("shared", &shared).is_err());
    }
    gpu.idle();
    assert_eq!(gpu.refused() - refused, 60);
    assert_eq!(gpu.holding(), before, "pictures and buffers of the driver, and things with memory of their own");
    assert!(gpu.memory() <= memory + (16 << 20));
    gpu.limit(u64::MAX);
    gpu.blank("large", large).expect("there is room again");
}

/// The card may not know how full it is. Then our own count has to do.
#[test]
fn a_card_that_does_not_count_is_not_asked() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    // SAFETY: every test is a program of its own (engine/.config/nextest.toml).
    unsafe { std::env::set_var("HEAVEN_WITHOUT", "VK_EXT_memory_budget") };
    let gpu = Gpu::new(None).unwrap();
    let _own = gpu.buffer("own", 64 << 20, Reach::Card).unwrap();
    // A driver that is asked all the same also counts what it keeps for itself.
    let report = gpu.memory_report();
    let ours: u64 = report.entries.iter().filter(|it| it.device_local).map(|it| it.size).sum();
    assert_eq!((gpu.memory(), report.vk_device_usage), (ours, ours));
}

/// Finding another block of the computer's memory takes the driver 20 ms, and a picture waits as long as whoever asks for it.
#[test]
fn four_wide_textures_travel_in_what_is_there() {
    let Some(gpu) = card() else { return };
    let there = || gpu.memory_report().blocks.host_capacity;
    let before = there();
    for _ in 0..3 {
        let some: Vec<_> = (0..4).map(|_| gpu.buffer("on its way", 22_369_632, Reach::Travel).unwrap()).collect();
        assert_eq!(there(), before, "while they travel");
        drop(some);
        gpu.idle();
        assert_eq!(there(), before, "and after it");
    }
}
