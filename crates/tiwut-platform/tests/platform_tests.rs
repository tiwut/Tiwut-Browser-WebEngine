use std::os::fd::AsRawFd;
use tiwut_platform::fonts::{create_font, font_metrics, rasterize_glyph, shape_text};
use tiwut_platform::ipc::UnixIpcSocket;
use tiwut_platform::shm::SharedMemory;

#[test]
fn shm_and_scm_rights_roundtrip() {
    let mut shm_a = SharedMemory::create(4096).expect("create shm");
    shm_a.as_mut_slice()[0..5].copy_from_slice(b"TIWUT");

    let (sock_a, sock_b_fd) = UnixIpcSocket::socketpair().expect("socketpair");
    let mut sock_b = UnixIpcSocket::from_raw_fd(sock_b_fd);

    sock_a
        .send_frame(b"share-buf", Some(shm_a.fd().as_raw_fd()))
        .expect("send frame with fd");

    let received = sock_b.recv_frame_blocking().expect("recv frame");
    assert_eq!(received.payload, b"share-buf");
    let remote_fd = received.attached_fd.expect("expected attached fd");

    let mut shm_b = SharedMemory::from_raw_fd(remote_fd, 4096).expect("map remote fd");
    assert_eq!(&shm_b.as_slice()[0..5], b"TIWUT");
    shm_b.as_mut_slice()[5..12].copy_from_slice(b"BROWSER");
    assert_eq!(&shm_a.as_slice()[0..12], b"TIWUTBROWSER");
}

#[test]
fn coretext_shape_and_rasterize() {
    let font = create_font("system-ui", 16.0, 500, false);
    let m = font_metrics(font);
    assert!(m.line_height > 10.0);

    let (glyphs, adv) = shape_text(font, "Hello Tiwut!");
    assert!(!glyphs.is_empty());
    assert!(adv > 20.0);

    let mut rasterized_any = false;
    for g in &glyphs {
        if let Some(bmp) = rasterize_glyph(tiwut_platform::fonts::FontHandle(g.font_handle), g.glyph_id, 2.0) {
            assert!(bmp.width > 0 && bmp.height > 0);
            assert!(!bmp.pixels.is_empty());
            rasterized_any = true;
            break;
        }
    }
    assert!(rasterized_any);
}
