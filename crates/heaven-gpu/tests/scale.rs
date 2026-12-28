//! How small a structure for rays can be. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use heaven_gpu::{Accel, Buffer, Gpu, Reach, Small};

/// A sheet of so many squares along each side.
fn sheet(gpu: &mut Gpu, side: u16) -> (Accel, [Buffer; 2]) {
    let points: Vec<[f32; 3]> = (0..=side).flat_map(|y| (0..=side).map(move |x| [f32::from(x), f32::from(y), f32::from(x * y % 7) * 0.1])).collect();
    let row = side + 1;
    let corners = |x: u16, y: u16| [y * row + x, y * row + x + 1, y * row + x + row, y * row + x + 1, y * row + x + row + 1, y * row + x + row];
    let indices: Vec<u16> = (0..side).flat_map(|y| (0..side).flat_map(move |x| corners(x, y))).collect();
    let mut a = gpu.buffer("points", size_of_val(&points[..]) as u64, Reach::Travel).unwrap();
    let mut b = gpu.buffer("triangles", size_of_val(&indices[..]) as u64, Reach::Travel).unwrap();
    (a.write(0, &points), b.write(0, &indices));
    let parts = [([0, indices.len() as u32], true)];
    let shape = Small { points: a.address, point_count: points.len() as u32, indices: b.address, parts: &parts };
    (gpu.once(|cmd| cmd.accel_small(&shape)).unwrap(), [a, b])
}

/// The answer to an older question stands in the same place until the card comes to the new one. A structure that is made as small as that
/// one is broken, and the card walks through it for ever.
#[test]
fn nobody_reads_an_answer_before_the_card_gave_it() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let mut gpu = Gpu::new(None).unwrap();
    let (small, _small) = sheet(&mut gpu, 2);
    let (large, _large) = sheet(&mut gpu, 90);
    let scale = gpu.scale(4).unwrap();
    assert_eq!(scale.read(&gpu, 1), None, "nobody asked anything yet");
    gpu.once(|cmd| {
        cmd.weigh(&small, &scale, 1);
        Ok(())
    })
    .unwrap();
    let little = scale.read(&gpu, 1).expect("the card is done");
    let (cmd, _) = gpu.begin().unwrap();
    cmd.weigh(&large, &scale, 1);
    let early = scale.read(cmd.gpu, 1);
    let value = gpu.submit(None, None).unwrap();
    assert_eq!(early, None, "that is the answer for the small one, which takes {little} bytes");
    gpu.wait(value).unwrap();
    let much = scale.read(&gpu, 1).expect("the card is done");
    assert!(much > 20 * little && much < large.bytes(), "{much} bytes after {little}, out of {}", large.bytes());
}
