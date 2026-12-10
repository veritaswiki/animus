pub const MAX_CONCURRENT_RELAY_DISPATCHES: usize = 32;
pub const MAX_RELAY_HOSTS_PER_FRAME: usize = 128;

mod direct;
#[cfg(test)]
#[path = "mesh_transport/direct_test.rs"]
mod direct_test;
mod relay_frame;
#[cfg(test)]
#[path = "mesh_transport/relay_frame_test.rs"]
mod relay_frame_test;

pub use direct::dispatch_direct_a2a_peer;
pub use relay_frame::try_handle_relay_mesh_frame;
