mod app_audio;
mod capture;
pub mod cue;
mod decode;
mod export;
mod import;
mod mic_capture;
mod player;
#[cfg(windows)]
mod process_loopback;
mod recorder;
mod resample;
mod speech_player;
mod splice;
mod stretch;
mod system;
mod track;
mod wav;
mod waveform;

pub use app_audio::{AppAudioTarget, next_target};
pub use capture::{AudioDevice, input_devices};
pub use decode::{CompressedReader, TrackReader, audio_track_ids, mp4_creation_time};
pub use export::export_mixed;
pub use import::{ImportError, ImportedAudio, MIN_IMPORT_SECONDS, import_audio};
pub use mic_capture::MicCapture;
pub use player::{MAX_SPEED, MIN_SPEED, Player};
pub use recorder::{
    CaptureHealth, Levels, MIC_FILE, Recorder, RecorderOptions, RecordingResult, SYSTEM_FILE,
    TrackHealth, TrackStatus,
};
pub use resample::{Resampler, resample};
pub use speech_player::SpeechPlayer;
pub use splice::{SplicePart, splice_tracks};
pub use track::{normalized_level, rms};
pub use wav::{
    SAMPLE_RATE, SampleEncoding, WavInfo, WavReader, WavWriter, duration_seconds, read_info,
    read_mono_16k, repair_wav, wav_bytes, write_wav, write_wav_16k,
};
pub use waveform::waveform_peaks;

#[cfg(any(windows, test))]
pub(crate) fn pcm16_packet_byte_len(frames: u32, channels: u16) -> Option<usize> {
    if channels == 0 {
        return None;
    }
    let bytes = (frames as usize)
        .checked_mul(usize::from(channels))?
        .checked_mul(std::mem::size_of::<i16>())?;
    if bytes > isize::MAX as usize {
        return None;
    }
    Some(bytes)
}

#[cfg(any(windows, test))]
pub(crate) fn decode_pcm16_to_mono_f32(bytes: &[u8], channels: u16) -> Vec<f32> {
    let channel_count = usize::from(channels);
    if channel_count == 0 {
        return Vec::new();
    }
    let frame_bytes = channel_count * std::mem::size_of::<i16>();
    bytes
        .chunks_exact(frame_bytes)
        .map(|frame| {
            frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32_768.0)
                .sum::<f32>()
                / f32::from(channels)
        })
        .collect()
}

#[cfg(test)]
mod pcm_tests {
    use super::*;

    #[test]
    fn decodes_unaligned_pcm16_stereo_frames_without_alignment_ub() {
        let mut raw = vec![0xFFu8];
        for sample in [16_384i16, 16_384, -32_768, 0] {
            raw.extend_from_slice(&sample.to_le_bytes());
        }
        let unaligned = &raw[1..];
        assert_eq!(unaligned.as_ptr() as usize % align_of::<i16>(), 1);
        let mono = decode_pcm16_to_mono_f32(unaligned, 2);
        assert_eq!(mono, vec![0.5, -0.5]);
    }

    #[test]
    fn pcm16_packet_byte_len_validates_channels_and_bounds() {
        assert_eq!(pcm16_packet_byte_len(0, 2), Some(0));
        assert_eq!(pcm16_packet_byte_len(480, 2), Some(1_920));
        assert_eq!(pcm16_packet_byte_len(480, 0), None);
        assert!(decode_pcm16_to_mono_f32(&[1, 2, 3, 4], 0).is_empty());
    }
}
