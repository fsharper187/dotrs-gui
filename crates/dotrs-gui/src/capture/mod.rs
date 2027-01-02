//! コーデック非依存・連続／ワンショット両対応の非同期フレームキャプチャ基盤です。

pub use self::frame::{CapturePixelFormat, CaptureTriggerKind, CapturedFrame};
pub use self::hub::{CaptureStats, FrameCaptureConfig, FrameCaptureHub};

pub mod frame;
pub mod hub;
