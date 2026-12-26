//! Tests, and programs that embed the headless interface, make and drop devices on many threads at a time.

use mesh_app::{Adapter, headless_state};

/// The Vulkan loader once unloaded the drivers in one thread while another began to use them.
#[test]
fn devices_come_and_go_on_many_threads() {
    std::thread::scope(|s| {
        for _ in 0..10 {
            s.spawn(|| (0..6).for_each(|_| drop(headless_state(Adapter::Auto).unwrap())));
        }
    });
}
