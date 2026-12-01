//! Device abstraction. Capture and sink hand/take 48 kHz mono f32; format conversion is the
//! device implementation's job. Callbacks run on the backend's real-time thread.

pub type PushFn = Box<dyn FnMut(&[f32]) + Send>; // capture -> engine, 48 kHz mono
pub type PullFn = Box<dyn FnMut(&mut [f32]) + Send>; // engine -> sink: must fill the whole slice
pub type ErrorFn = Box<dyn FnMut(DeviceError) + Send>;

#[derive(Debug, Clone, PartialEq)]
pub enum MicSelection {
    Default,
    Named(String),
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DeviceError {
    #[error("device not found: {0}")]
    NotFound(String),
    #[error("device lost")]
    Lost,
    #[error("audio backend: {0}")]
    Backend(String),
}

pub trait CaptureSource: Send {
    fn start(&mut self, push: PushFn, on_error: ErrorFn) -> Result<(), DeviceError>;
    fn stop(&mut self);
}

pub trait Sink: Send {
    fn start(&mut self, pull: PullFn, on_error: ErrorFn) -> Result<(), DeviceError>;
    fn stop(&mut self);
}

pub trait DeviceFactory: Send {
    fn open_capture(&self, sel: &MicSelection) -> Result<Box<dyn CaptureSource>, DeviceError>;
    fn open_sink(&self) -> Result<Box<dyn Sink>, DeviceError>;
    fn default_capture_name(&self) -> Option<String>;
}
