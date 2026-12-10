//! What the tests that draw on a graphics card share.

use eframe::wgpu;

/// A card to draw on, if this machine has one that can be used without a
/// window. DirectX is left out: with no window it crashes on some cards.
pub(crate) fn card() -> Option<(wgpu::Device, wgpu::Queue)> {
    let mut described = wgpu::InstanceDescriptor::new_without_display_handle();
    described.backends = wgpu::Backends::VULKAN | wgpu::Backends::GL | wgpu::Backends::METAL;
    let instance = wgpu::Instance::new(described);
    pollster::block_on(async {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .ok()?;
        adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .ok()
    })
}

/// The picture's bytes, brought back from the card.
pub(crate) fn read(device: &wgpu::Device, queue: &wgpu::Queue, picture: &wgpu::Texture) -> Vec<u8> {
    let (width, height) = (picture.width(), picture.height());
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        picture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        picture.size(),
    );
    queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = buffer.get_mapped_range(..);
    bytes
        .chunks(row as usize)
        .flat_map(|line| &line[..width as usize * 4])
        .copied()
        .collect()
}
