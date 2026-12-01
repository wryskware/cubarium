//! A resize or camera switch drains the old ring. A finished submission alone
//! does not guarantee that its callback has handed the mapping back to the presenter.
use super::*;
use std::sync::mpsc;

#[test]
fn changing_view_cannot_spin_on_a_finished_frame_with_no_map_reply() {
    let gpu = Arc::new(Gpu::open_with_cache_dir(None).unwrap());
    let mut target = Headless::new(&gpu, (1, 1), 1).unwrap();
    assert!(target.readback.submit(&gpu, gpu.encoder("one pixel"), &target.texture, 1).unwrap());
    let (_, sub) = target.readback.oldest().unwrap();
    assert!(gpu.wait_until(sub, Instant::now() + Duration::from_secs(2)).unwrap());
    // Hold back just the successful callback result. Restore it after the assertion's
    // deadline so even a defective drain can finish and release its resources.
    let ready = target.readback.slots[0].ready.clone();
    let reply = ready.lock().unwrap().take().expect("completed map");
    assert!(reply.is_ok());
    let waits = gpu.waits();
    let device = gpu.clone();
    let (start, started) = mpsc::channel();
    let (done, drained) = mpsc::channel();
    std::thread::spawn(move || {
        start.send(()).unwrap();
        let result = target.readback.drain_rows(&device, |_, _| {});
        done.send(result).unwrap();
    });
    started.recv_timeout(Duration::from_secs(1)).unwrap();
    let result = drained.recv_timeout(Duration::from_millis(100));
    let gpu_waits = gpu.waits() - waits;
    *ready.lock().unwrap() = Some(reply);
    if result.is_err() { drained.recv_timeout(Duration::from_secs(2)).expect("rescue callback").ok(); }
    assert!(result.is_ok(), "resize still blocked after 100 ms, {gpu_waits} waits for one finished submit");
    assert!(gpu_waits <= 1, "waited {gpu_waits} times on the same completed submission");
}

#[test]
fn a_handoff_callback_running_on_another_poller_can_finish_the_drain() {
    use crate::handoff::{SlotRing, SlotTicket};

    let gpu = Arc::new(Gpu::open_with_cache_dir(None).unwrap());
    let mut target = Headless::new(&gpu, (1, 1), 1).unwrap();
    assert!(target.readback.submit(&gpu, gpu.encoder("one pixel"), &target.texture, 17).unwrap());
    let (_, sub) = target.readback.oldest().unwrap();
    let guard = Duration::from_secs(2);
    assert!(gpu.wait_until(sub, Instant::now() + guard).unwrap());

    // The map completed; only the external copy's callback remains.
    let ring = Arc::new(Mutex::new(SlotRing::new(1)));
    let (i, serial) = ring.lock().unwrap().begin().unwrap();
    let ticket = Arc::new(SlotTicket::new(ring, 1, i, serial, (1, 1)));
    let slot = &mut target.readback.slots[0];
    slot.handoff = Some(ticket.clone());
    slot.callbacks_due += 1;
    let callbacks = slot.callbacks.clone();
    let (entered, waiting) = mpsc::channel();
    gpu.queue.on_submitted_work_done(move || entered.send(()).unwrap());
    let waits = gpu.waits();
    let device = gpu.clone();
    let (done, drained) = mpsc::channel();
    std::thread::spawn(move || {
        let result = target.readback.drain_rows(&device, |tag, rows| {
            assert_eq!(tag, 17);
            assert!(rows.handoff.unwrap().done());
        });
        done.send(result).unwrap();
    });
    waiting.recv_timeout(guard).unwrap();
    ticket.mark_done();
    callbacks.ring();
    assert_eq!(drained.recv_timeout(guard).unwrap().unwrap(), 1);
    assert_eq!(gpu.waits() - waits, 1);
}
