//! Real-time audio analysis for MixMaster AI.

pub mod analysis;
pub mod stereo;
pub mod synth;

pub use analysis::{
    now_ms, to_db, ChannelAnalysis, ChannelAnalyzer, FeedbackPeak, StereoAnalysis, StereoAnalyzer,
    BAND_EDGES, BAND_LABELS, DB_FLOOR, HIST_BANDS, SPECTRUM_BANDS,
};
pub use synth::{sine_block, white_noise, SignalGen, Source};
