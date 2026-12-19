//! Device adapters and lifecycle. Endpoint enumeration never starts a stream.
//! Every measurement pair comes from one callback and one hardware clock.

use cpal::traits::{DeviceTrait, HostTrait};

use crate::{Error, Format, Result};

#[cfg(all(windows, target_arch = "x86_64"))]
mod asio;
mod audition;
mod capture;
mod queue;
mod rolling;

pub use audition::Audition;
pub use capture::{Capture, CaptureResult};
pub use rolling::{Live, MEMORY_SECONDS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Input,
    #[cfg(windows)]
    Loopback,
    #[cfg(all(windows, target_arch = "x86_64"))]
    Asio,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Input => {
                if cfg!(windows) {
                    "WASAPI"
                } else {
                    "Input"
                }
            }
            #[cfg(windows)]
            Self::Loopback => "Loopback",
            #[cfg(all(windows, target_arch = "x86_64"))]
            Self::Asio => "ASIO",
        }
    }

    pub fn is_loopback(self) -> bool {
        #[cfg(windows)]
        {
            self == Self::Loopback
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub backend: Backend,
    pub name: String,
    pub default: bool,
    id: String,
}

#[derive(Clone, Debug)]
pub struct Specification {
    pub rate: u32,
    pub channels: Vec<String>,
    pub buffer: Option<usize>,
}

impl Endpoint {
    /// Query the selected driver only. May block in driver code. Call this on
    /// a worker, never on the UI or real-time callback.
    pub fn probe(&self) -> Result<Specification> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self.backend == Backend::Asio {
            return asio::probe(self);
        }
        let (_, config) = self.system_device()?;
        let count = usize::from(config.channels());
        let rate = config.sample_rate();
        check_shape(rate, count)?;
        Ok(Specification {
            rate,
            channels: (1..=count).map(|i| format!("CH {i}")).collect(),
            buffer: None,
        })
    }

    fn system_device(&self) -> Result<(cpal::Device, cpal::SupportedStreamConfig)> {
        let id = self.id.parse::<cpal::DeviceId>().map_err(device_error)?;
        let device = cpal::default_host()
            .device_by_id(&id)
            .ok_or_else(|| Error::Device("device disconnected".into()))?;
        let config = if self.backend.is_loopback() {
            device.default_output_config()
        } else {
            device.default_input_config()
        }
        .map_err(device_error)?;
        Ok((device, config))
    }
}

fn check_shape(rate: u32, channels: usize) -> Result<()> {
    Format::new(rate, channels > 1)?;
    if !(1..=256).contains(&channels) {
        return Err(Error::Channels(channels));
    }
    Ok(())
}

fn device_error(e: impl std::fmt::Display) -> Error {
    Error::Device(e.to_string())
}

pub fn list() -> Result<Vec<Endpoint>> {
    let host = cpal::default_host();
    let default_in = host.default_input_device().and_then(|d| d.id().ok());
    #[cfg(windows)]
    let default_out = host.default_output_device().and_then(|d| d.id().ok());
    let mut inputs = Vec::new();
    let mut error = None;
    match host.devices() {
        Ok(devices) => {
            for d in devices {
                let Ok(id) = d.id() else {
                    continue;
                };
                let name = d
                    .description()
                    .map(|desc| desc.name().to_owned())
                    .unwrap_or_else(|_| id.to_string());
                if d.supports_input() {
                    inputs.push(Endpoint {
                        backend: Backend::Input,
                        name: name.clone(),
                        default: Some(&id) == default_in.as_ref(),
                        id: id.to_string(),
                    });
                }
                #[cfg(windows)]
                if d.supports_output() {
                    inputs.push(Endpoint {
                        backend: Backend::Loopback,
                        name,
                        default: Some(&id) == default_out.as_ref(),
                        id: id.to_string(),
                    });
                }
            }
        }
        Err(e) => error = Some(device_error(e)),
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    match maolan_asio::drivers() {
        Ok(drivers) => inputs.extend(drivers.into_iter().map(|driver| Endpoint {
            backend: Backend::Asio,
            name: driver.name,
            default: false,
            id: driver.clsid.to_string(),
        })),
        Err(e) => error = Some(device_error(e)),
    }
    if inputs.is_empty()
        && let Some(err) = error
    {
        return Err(err);
    }
    inputs.sort_by_key(|d| {
        (
            d.backend.is_loopback(),
            !d.default,
            d.backend.label(),
            d.name.to_lowercase(),
        )
    });
    Ok(inputs)
}
