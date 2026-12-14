use editor_gpu::compositing::Picture;
use std::rc::Rc;

pub fn offline_slate_picture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (Rc<Picture>, (u32, u32)) {
    const W: u32 = 640;
    const H: u32 = 360;
    let mut rgba = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let idx = ((y * W + x) * 4) as usize;
            let border = !(14..W - 14).contains(&x) || !(14..H - 14).contains(&y);
            let stripe = ((x + y) / 14).is_multiple_of(2);
            let (r, g, b) = if border {
                if stripe { (185, 34, 46) } else { (44, 16, 22) }
            } else if ((x + y) / 36).is_multiple_of(2) {
                (28, 17, 22)
            } else {
                (22, 13, 18)
            };
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    let bx0 = 104u32;
    let bx1 = W - 104;
    let by0 = 132u32;
    let by1 = H - 132;
    for y in by0..by1 {
        for x in bx0..bx1 {
            let idx = ((y * W + x) * 4) as usize;
            let edge = x <= bx0 + 2 || x >= bx1 - 3 || y <= by0 + 2 || y >= by1 - 3;
            let (r, g, b) = if edge { (220, 62, 72) } else { (16, 12, 16) };
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    let glyph = |ch: u8| -> [u8; 7] {
        match ch {
            b'M' => [
                0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
            ],
            b'E' => [
                0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
            ],
            b'D' => [
                0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
            ],
            b'I' => [
                0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
            ],
            b'A' => [
                0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
            ],
            b'O' => [
                0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
            ],
            b'F' => [
                0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
            ],
            b'L' => [
                0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
            ],
            b'N' => [
                0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
            ],
            _ => [0; 7],
        }
    };
    let text = b"MEDIA OFFLINE";
    let scale = 4u32;
    let total_w = (text.len() as u32 * 6 - 1) * scale;
    let start_x = (W - total_w) / 2;
    let start_y = (H - 7 * scale) / 2;
    for (ci, &ch) in text.iter().enumerate() {
        let rows = glyph(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (bits >> (4 - rx)) & 1 == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = start_x + (ci as u32 * 6 + rx) * scale + dx;
                        let py = start_y + ry as u32 * scale + dy;
                        let idx = ((py * W + px) * 4) as usize;
                        rgba[idx] = 248;
                        rgba[idx + 1] = 232;
                        rgba[idx + 2] = 232;
                        rgba[idx + 3] = 255;
                    }
                }
            }
        }
    }
    (
        Rc::new(Picture::upload(device, queue, &rgba, (W, H))),
        (W, H),
    )
}
