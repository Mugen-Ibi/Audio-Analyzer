//! Input-only ASIO for Win64. Use the ABI, registry and COM ownership from
//! maolan-asio, but own the callback table AND the buffer descriptions for the
//! entire stream. Some drivers retain those pointers until disposeBuffers.
//!
//! Safety boundary: the installed driver must honor the IASIO contract, in
//! particular its reported buffer shapes and lifetimes. No Rust reference
//! into driver memory leaves the buffer-switch call. No callback allocates,
//! blocks, calls COM, unwinds, or observes the UI.
#![allow(unsafe_code)]

use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering::SeqCst},
};

use super::{Endpoint, Specification, check_shape, device_error, queue::Writer};
use crate::{Error, Result};
use maolan_asio::{abi::*, com, drivers};

const GAP: u32 = 1;
const RESET: u32 = 2;
static FLAGS: AtomicU32 = AtomicU32::new(0);
// The ABI has no user data pointer. Enforce one session, including probe
// and teardown, and a single in-flight data callback within that session.
static OPEN: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
static STATE: AtomicPtr<Callback> = AtomicPtr::new(ptr::null_mut());

struct Lease;

impl Drop for Lease {
    fn drop(&mut self) {
        OPEN.store(false, SeqCst);
    }
}

struct Driver {
    // Drop in declaration order: release COM object before apartment.
    object: com::DriverPtr,
    _apartment: com::ComGuard,
    _lease: Lease,
    spec: Specification,
    encodings: Vec<i32>,
}

fn check(code: i32, name: &str) -> Result<()> {
    if matches!(code, ASE_OK | ASE_SUCCESS) {
        Ok(())
    } else {
        Err(Error::Device(format!("ASIO {name} ({code})")))
    }
}

impl Driver {
    fn open(endpoint: &Endpoint) -> Result<Self> {
        if OPEN.swap(true, SeqCst) {
            return Err(Error::Device("another ASIO session is active".into()));
        }
        let lease = Lease;
        let apartment = com::initialize().map_err(|e| Error::Device(format!("COM {e:?}")))?;
        let info = drivers()?
            .into_iter()
            .find(|d| d.clsid.to_string() == endpoint.id)
            .ok_or_else(|| Error::Device("ASIO driver is no longer installed".into()))?;
        let object = com::create_driver(&info).map_err(device_error)?;
        let (mut inputs, mut outputs, mut rate) = (0, 0, 0.);
        let (mut min, mut max, mut preferred, mut granularity) = (0, 0, 0, 0);
        let mut channels = Vec::new();
        let mut encodings = Vec::new();
        // SAFETY: create_driver queried an IASIO object in this apartment.
        // All out-parameters are live, correctly sized ABI records. Never
        // set the sample rate or open outputs, even when the clock is idle.
        unsafe {
            let this = ptr::from_ref(object.as_asio()).cast_mut();
            let v = &*(*this).lp_vtbl;
            let init = (v.init)(this, ptr::null_mut());
            if init != ASIO_TRUE {
                let mut message = [0u8; 128];
                (v.get_error_message)(this, message.as_mut_ptr());
                let len = message.iter().position(|&c| c == 0).unwrap_or(128);
                let message = String::from_utf8_lossy(&message[..len]);
                let details = if message.trim().is_empty() {
                    format!("init returned {init}")
                } else {
                    message.into_owned()
                };
                return Err(Error::Device(format!("{}: {details}", endpoint.name)));
            }
            check(
                (v.get_channels)(this, &mut inputs, &mut outputs),
                "channels",
            )?;
            check((v.get_sample_rate)(this, &mut rate), "sample rate")?;
            check_shape(rate as u32, inputs as usize)?;
            if rate.fract() != 0. {
                return Err(Error::Device("non-integral sample rate".into()));
            }
            check(
                (v.get_buffer_size)(this, &mut min, &mut max, &mut preferred, &mut granularity),
                "buffer size",
            )?;
            if !(1..=65_536).contains(&preferred) || preferred < min || preferred > max {
                return Err(Error::Device("invalid ASIO buffer size".into()));
            }
            for index in 0..inputs {
                let mut ch = AsioChannelInfo {
                    channel: index,
                    is_input: 1,
                    is_active: 0,
                    channel_group: 0,
                    sample_type: 0,
                    name: [0; 32],
                };
                check((v.get_channel_info)(this, &mut ch), "channel info")?;
                let len = ch.name.iter().position(|&c| c == 0).unwrap_or(32);
                channels.push(format!(
                    "{} · {}",
                    index + 1,
                    String::from_utf8_lossy(&ch.name[..len])
                ));
                encodings.push(ch.sample_type);
            }
        }
        Ok(Self {
            object,
            _apartment: apartment,
            _lease: lease,
            encodings,
            spec: Specification {
                rate: rate as u32,
                channels,
                buffer: Some(preferred as usize),
            },
        })
    }

    fn raw(&self) -> *mut Iasio {
        // SAFETY: the COM reference stays owned by self on this thread.
        unsafe { ptr::from_ref(self.object.as_asio()).cast_mut() }
    }
}

pub(super) fn probe(endpoint: &Endpoint) -> Result<Specification> {
    Ok(Driver::open(endpoint)?.spec)
}

#[derive(Clone, Copy)]
struct Plane {
    buffers: [*mut c_void; 2],
    encoding: i32,
}

impl Plane {
    fn supported(ty: i32) -> bool {
        matches!(
            ty,
            ASIOST_INT16_LSB
                | ASIOST_INT24_LSB
                | ASIOST_INT32_LSB
                | ASIOST_FLOAT32_LSB
                | ASIOST_FLOAT64_LSB
        )
    }

    unsafe fn sample(self, index: usize, frame: usize) -> f32 {
        let p = self.buffers[index];
        // SAFETY: called only for the driver's current half-buffer and an
        // in-range frame. Packed 24-bit samples and unaligned starts are legal.
        unsafe {
            match self.encoding {
                ASIOST_INT16_LSB => p.cast::<i16>().add(frame).read_unaligned() as f32 / 32768.,
                ASIOST_INT24_LSB => {
                    let [a, b, c] = p.cast::<[u8; 3]>().add(frame).read_unaligned();
                    i32::from_le_bytes([0, a, b, c]) as f32 / 2147483648.
                }
                ASIOST_INT32_LSB => {
                    p.cast::<i32>().add(frame).read_unaligned() as f32 / 2147483648.
                }
                ASIOST_FLOAT32_LSB => p.cast::<f32>().add(frame).read_unaligned(),
                ASIOST_FLOAT64_LSB => p.cast::<f64>().add(frame).read_unaligned() as f32,
                _ => 0.,
            }
        }
    }
}

struct Callback {
    planes: [Plane; 2],
    frames: usize,
    writer: Writer,
}

extern "C" fn switch(index: i32, _: AsioBool) {
    if !matches!(index, 0 | 1) || BUSY.swap(true, SeqCst) {
        FLAGS.fetch_or(GAP, SeqCst);
        return;
    }
    let current = STATE.load(SeqCst);
    if !current.is_null() {
        // SAFETY: BUSY grants exclusive access. Teardown first unpublishes
        // STATE, then waits for BUSY before freeing buffers or the writer.
        let state = unsafe { &mut *current };
        let [left, right] = state.planes;
        state.writer.write(state.frames, |frame| {
            // SAFETY: the two half-buffer indices and all pointers were
            // validated, and write only requests samples 0..frames.
            unsafe {
                [
                    left.sample(index as usize, frame),
                    right.sample(index as usize, frame),
                ]
            }
        });
    }
    BUSY.store(false, SeqCst);
}

extern "C" fn timed(params: *mut AsioTime, index: i32, direct: AsioBool) -> *mut AsioTime {
    switch(index, direct);
    params
}

extern "C" fn rate_changed(_: f64) {
    FLAGS.fetch_or(RESET, SeqCst);
}

extern "C" fn message(selector: i32, value: i32, _: *mut c_void, _: *mut f64) -> i32 {
    match selector {
        K_ASIO_SELECTOR_SUPPORTED => i32::from(matches!(
            value,
            K_ASIO_ENGINE_VERSION
                | K_ASIO_RESET_REQUEST
                | K_ASIO_RESYNC_REQUEST
                | K_ASIO_LATENCIES_CHANGED
                | K_ASIO_BUFFER_SIZE_CHANGE
                | K_ASIO_OVERLOAD
                | K_ASIO_SUPPORTS_TIME_INFO
        )),
        K_ASIO_ENGINE_VERSION => 2,
        K_ASIO_RESET_REQUEST | K_ASIO_BUFFER_SIZE_CHANGE => {
            FLAGS.fetch_or(RESET, SeqCst);
            1
        }
        K_ASIO_RESYNC_REQUEST | K_ASIO_OVERLOAD => {
            FLAGS.fetch_or(GAP, SeqCst);
            1
        }
        K_ASIO_LATENCIES_CHANGED | K_ASIO_SUPPORTS_TIME_INFO => 1,
        _ => 0,
    }
}

/// Declared after the callback table and buffer descriptors so both of them
/// outlive stop and dispose, including on early return or unwinding.
struct Active<'a> {
    driver: &'a Driver,
    started: bool,
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        let state = STATE.swap(ptr::null_mut(), SeqCst);
        while BUSY.load(SeqCst) {
            std::thread::yield_now();
        }
        let this = self.driver.raw();
        // SAFETY: state is now inaccessible to all callbacks and the COM
        // apartment and all driver-visible allocations are still alive.
        unsafe {
            let v = &*(*this).lp_vtbl;
            if self.started {
                (v.stop)(this);
            }
            (v.dispose_buffers)(this);
            if !state.is_null() {
                drop(Box::from_raw(state));
            }
        }
    }
}

pub(super) fn stream<T>(
    endpoint: &Endpoint,
    writer: Writer,
    run: impl FnOnce(u32, &mut dyn FnMut() -> Result<bool>) -> Result<T>,
) -> Result<T> {
    let driver = Driver::open(endpoint)?;
    let route = writer.route.validate(driver.spec.channels.len())?;
    let frames = driver.spec.buffer.expect("preferred driver size");
    let indices = [route.left(), route.right().unwrap_or(route.left())];
    let mut infos = Vec::new();
    for &i in indices
        .iter()
        .take(1 + usize::from(route.right().is_some()))
    {
        if !Plane::supported(driver.encodings[i]) {
            return Err(Error::Device(format!(
                "unsupported ASIO encoding {}",
                driver.encodings[i]
            )));
        }
        infos.push(AsioBufferInfo {
            is_input: 1,
            channel: i as i32,
            buffers: [ptr::null_mut(); 2],
        });
    }
    let mut table = Box::new(AsioCallbacks {
        buffer_switch: Some(switch),
        sample_rate_did_change: Some(rate_changed),
        asio_message: Some(message),
        buffer_switch_time_info: Some(timed),
    });
    let this = driver.raw();
    FLAGS.store(0, SeqCst);
    // SAFETY: the two allocations stay fixed and live until after Active
    // is dropped. Each description refers to a real input on this driver.
    unsafe {
        check(
            ((*(*this).lp_vtbl).create_buffers)(
                this,
                infos.as_mut_ptr(),
                infos.len() as i32,
                frames as i32,
                &mut *table,
            ),
            "create input buffers",
        )?;
    }
    let mut active = Active {
        driver: &driver,
        started: false,
    };
    if infos
        .iter()
        .any(|info| info.buffers.iter().any(|p| p.is_null()))
    {
        return Err(Error::Device("missing ASIO buffer".into()));
    }
    let planes = std::array::from_fn(|i| Plane {
        encoding: driver.encodings[indices[i]],
        buffers: infos[i.min(infos.len() - 1)].buffers,
    });
    let state = Box::into_raw(Box::new(Callback {
        planes,
        frames,
        writer,
    }));
    STATE.store(state, SeqCst);
    // SAFETY: buffers and the complete callback state are installed.
    unsafe {
        check(((*(*this).lp_vtbl).start)(this), "start")?;
    }
    active.started = true;
    let result = run(driver.spec.rate, &mut || {
        let flags = FLAGS.swap(0, SeqCst);
        if flags & RESET != 0 {
            return Err(Error::Device(
                "ASIO configuration changed; reconnect".into(),
            ));
        }
        Ok(flags & GAP != 0)
    });
    drop(active);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Route, device::queue};

    #[test]
    fn native_samples_include_unaligned_packed_pcm_and_float_overs() {
        for (encoding, bytes, expected) in [
            (ASIOST_INT16_LSB, (-16384i16).to_le_bytes().to_vec(), -0.5),
            (ASIOST_INT24_LSB, vec![0, 0, 128], -1.),
            (ASIOST_INT24_LSB, vec![1, 0, 0], 1. / 8388608.),
            (ASIOST_INT24_LSB, vec![255, 255, 255], -1. / 8388608.),
            (ASIOST_INT32_LSB, (1i32 << 29).to_le_bytes().to_vec(), 0.25),
            (ASIOST_FLOAT32_LSB, 1.2f32.to_le_bytes().to_vec(), 1.2),
            (
                ASIOST_FLOAT64_LSB,
                (-1.125f64).to_le_bytes().to_vec(),
                -1.125,
            ),
        ] {
            assert!(Plane::supported(encoding));
            let mut buffer = vec![0u8; bytes.len() + 1];
            buffer.extend_from_slice(&bytes);
            let plane = Plane {
                encoding,
                buffers: [ptr::null_mut(), buffer[1..].as_mut_ptr().cast()],
            };
            // SAFETY: second half contains two fully initialized samples.
            unsafe {
                assert_eq!(plane.sample(1, 0), 0.);
                assert_eq!(plane.sample(1, 1), expected);
            }
        }
        assert!(!Plane::supported(-1));
    }

    #[test]
    fn callback_selects_the_right_half_reports_gaps_and_never_allocates() {
        // Unit tests never open hardware. The other ignored device tests
        // are separate executables and cannot share these callback globals.
        assert!(!OPEN.swap(true, SeqCst));
        let _lease = Lease;
        FLAGS.store(0, SeqCst);
        let (writer, mut rx) = queue::queue(Route::first(2).unwrap(), Default::default());
        let mut left = [[0.25f32; 257], [-0.5f32; 257]];
        let mut right = [[-0.75f32; 257], [1.125f32; 257]];
        let planes = [&mut left, &mut right].map(|halves| Plane {
            buffers: halves.each_mut().map(|b| b.as_mut_ptr().cast()),
            encoding: ASIOST_FLOAT32_LSB,
        });
        let mut state = Callback {
            planes,
            frames: 257,
            writer,
        };
        STATE.store(&raw mut state, SeqCst);
        let counts = allocation_counter::measure(|| {
            switch(1, 0);
            timed(ptr::null_mut(), 0, 0);
            switch(2, 0);
        });
        STATE.store(ptr::null_mut(), SeqCst);
        switch(0, 0);
        assert_eq!(counts.count_total, 0);
        assert_eq!(FLAGS.swap(0, SeqCst), GAP);
        for pair in [[-0.5, 1.125], [0.25, -0.75]] {
            assert_eq!(rx.pop().unwrap().frames(), &[pair; 256]);
            assert_eq!(rx.pop().unwrap().frames(), &[pair]);
        }
        assert!(rx.pop().is_err());
        message(K_ASIO_OVERLOAD, 0, ptr::null_mut(), ptr::null_mut());
        rate_changed(88200.);
        assert_eq!(FLAGS.swap(0, SeqCst), GAP | RESET);
    }
}
