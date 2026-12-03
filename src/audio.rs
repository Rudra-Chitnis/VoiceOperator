use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream};
use rtrb::RingBuffer;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SILENCE_DURATION: Duration = Duration::from_millis(1800);
const MAX_RECORDING_DURATION: Duration = Duration::from_secs(30);
const STARTUP_GRACE: Duration = Duration::from_millis(800);
const MONITOR_INTERVAL: Duration = Duration::from_millis(100);
const SILENCE_THRESHOLD: f32 = 0.006;
const MIN_CAPTURE_RMS: f32 = 0.003;
const MIN_CAPTURE_PEAK: f32 = 0.005;

pub fn list_input_devices() {
    let host = cpal::default_host();
    let default_name = host.default_input_device().map(|device| device.to_string());
    println!("\nAvailable microphone/audio input devices:");
    match host.input_devices() {
        Ok(devices) => {
            let mut found = false;
            for (index, device) in devices.enumerate() {
                found = true;
                let name = device.to_string();
                let marker = if default_name.as_deref() == Some(name.as_str()) {
                    " [system default]"
                } else {
                    ""
                };
                match device.default_input_config() {
                    Ok(config) => println!(
                        "  {}. {}{} — {:?}, {} Hz, {} channel(s)",
                        index + 1,
                        name,
                        marker,
                        config.sample_format(),
                        config.sample_rate(),
                        config.channels()
                    ),
                    Err(error) => println!(
                        "  {}. {}{} — config unavailable: {error}",
                        index + 1,
                        name,
                        marker
                    ),
                }
            }
            if !found {
                println!("No input devices found.");
            }
        }
        Err(error) => println!("Failed to enumerate input devices: {error}"),
    }
    match default_name {
        Some(name) => println!("\nSystem default input device: {name}"),
        None => println!("\nNo default input device found."),
    }
}

/// Captures mono audio into a bounded lock-free queue and writes the completed
/// recording to a unique temporary WAV. The real-time callback never locks,
/// allocates, or grows a buffer. The caller owns and should remove the path.
pub fn capture_audio_until_silence(on_listening: impl FnOnce()) -> Result<PathBuf, String> {
    capture_audio_internal(on_listening)
}

fn capture_audio_internal(on_listening: impl FnOnce()) -> Result<PathBuf, String> {
    let host = cpal::default_host();
    let device = select_input_device(&host)?;
    let device_name = device.to_string();
    println!("\nSelected microphone: {device_name}");
    let supported_config = device
        .default_input_config()
        .map_err(|error| format!("Could not read the microphone configuration: {error}"))?;
    let sample_format = supported_config.sample_format();
    let stream_config = supported_config.config();
    let sample_rate = stream_config.sample_rate;
    let channels = stream_config.channels as usize;
    println!("Input format: {sample_format:?}, {sample_rate} Hz, {channels} channel(s)");
    if channels == 0 || sample_rate == 0 {
        return Err("Microphone reported an invalid sample configuration.".into());
    }

    let capacity = (sample_rate as usize)
        .checked_mul(MAX_RECORDING_DURATION.as_secs() as usize)
        .ok_or_else(|| "Could not allocate the bounded microphone buffer.".to_string())?;
    let (producer, mut consumer) = RingBuffer::<f32>::new(capacity);
    let dropped_frames = Arc::new(AtomicU64::new(0));
    let stream_errors = Arc::new(AtomicU64::new(0));
    let xrun_errors = Arc::new(AtomicU64::new(0));
    let first_error_kind = Arc::new(AtomicU8::new(0));
    let callback_metrics = Arc::new(CallbackMetrics::default());
    macro_rules! stream_for {
        ($sample:ty) => {
            build_stream::<$sample>(
                &device,
                stream_config.clone(),
                producer,
                channels,
                Arc::clone(&dropped_frames),
                Arc::clone(&stream_errors),
                Arc::clone(&xrun_errors),
                Arc::clone(&first_error_kind),
                Arc::clone(&callback_metrics),
            )
        };
    }
    let stream_result: Result<Stream, cpal::Error> = match sample_format {
        SampleFormat::F32 => stream_for!(f32),
        SampleFormat::F64 => stream_for!(f64),
        SampleFormat::I8 => stream_for!(i8),
        SampleFormat::I16 => stream_for!(i16),
        SampleFormat::I24 => stream_for!(cpal::I24),
        SampleFormat::I32 => stream_for!(i32),
        SampleFormat::I64 => stream_for!(i64),
        SampleFormat::U8 => stream_for!(u8),
        SampleFormat::U16 => stream_for!(u16),
        SampleFormat::U24 => stream_for!(cpal::U24),
        SampleFormat::U32 => stream_for!(u32),
        SampleFormat::U64 => stream_for!(u64),
        other => {
            return Err(format!("Unsupported microphone sample format: {other:?}"));
        }
    };
    let stream = match stream_result {
        Ok(stream) => stream,
        Err(error) => return Err(format!("Could not open microphone input stream: {error}")),
    };
    println!("Microphone input stream opened successfully.");
    if let Err(error) = stream.play() {
        return Err(format!("Could not start microphone input stream: {error}"));
    }

    on_listening();
    println!("Microphone active; silence stops capture (maximum 30 seconds).");
    let recording_start = Instant::now();
    let mut silence_start = None;
    let mut stopped_for_silence = false;
    let mut samples = Vec::with_capacity(capacity.min(sample_rate as usize * 8));
    let mut check = Vec::with_capacity((sample_rate as usize / 10).max(1));
    let mut max_queue_occupancy = 0usize;
    loop {
        std::thread::sleep(MONITOR_INTERVAL);
        check.clear();
        max_queue_occupancy = max_queue_occupancy.max(capacity - consumer.slots());
        while let Ok(sample) = consumer.pop() {
            samples.push(sample);
            check.push(sample);
        }
        let elapsed = recording_start.elapsed();
        if elapsed >= MAX_RECORDING_DURATION {
            println!("Maximum recording duration reached.");
            break;
        }
        if elapsed < STARTUP_GRACE || check.is_empty() {
            continue;
        }
        let rms =
            (check.iter().map(|sample| sample * sample).sum::<f32>() / check.len() as f32).sqrt();
        if rms < SILENCE_THRESHOLD {
            let start = silence_start.get_or_insert_with(Instant::now);
            if start.elapsed() >= SILENCE_DURATION {
                stopped_for_silence = true;
                break;
            }
        } else {
            silence_start = None;
        }
        let peak = peak_amplitude(&check);
        println!(
            "Recording... {}s | RMS {rms:.5} | peak {peak:.5}",
            elapsed.as_secs()
        );
    }
    drop(stream);
    while let Ok(sample) = consumer.pop() {
        samples.push(sample);
    }
    let recording_duration = recording_start.elapsed();
    let drops = dropped_frames.load(Ordering::Relaxed);
    let errors = stream_errors.load(Ordering::Relaxed);
    let xruns = xrun_errors.load(Ordering::Relaxed);
    let first_error = match first_error_kind.load(Ordering::Relaxed) {
        1 => "Xrun",
        2 => "RealtimeDenied",
        3 => "other CPAL error",
        _ => "none",
    };
    let callback_count = callback_metrics.count.load(Ordering::Relaxed);
    let min_callback_frames = if callback_count == 0 {
        0
    } else {
        callback_metrics.min_frames.load(Ordering::Relaxed)
    };
    let max_callback_frames = callback_metrics.max_frames.load(Ordering::Relaxed);
    let max_callback_time_us = callback_metrics.max_duration_ns.load(Ordering::Relaxed) / 1_000;
    let stats = signal_stats(&samples);
    println!("Microphone samples arriving: {}.", stats.count > 0);
    println!("Capture stopped by silence: {stopped_for_silence}.");
    println!(
        "CPAL input errors: {errors} (xruns: {xruns}, first class: {first_error}); application queue drops: {drops}; maximum queue occupancy: {max_queue_occupancy}/{capacity} mono samples."
    );
    println!(
        "Input callbacks: {callback_count}; buffer frames min/max: {min_callback_frames}/{}; longest callback processing time: {max_callback_time_us} µs.",
        if callback_count == 0 {
            0
        } else {
            max_callback_frames
        }
    );
    println!(
        "Captured mono samples: {}; audio duration: {:.2}s; whole-recording RMS: {:.6}; peak: {:.6}.",
        stats.count,
        samples.len() as f64 / sample_rate as f64,
        stats.rms,
        stats.peak
    );
    println!(
        "Wall-clock capture duration: {:.2}s.",
        recording_duration.as_secs_f32()
    );
    if drops > 0 || errors > 0 {
        return Err(
            "Microphone capture lost samples or reported a stream error; no command was routed."
                .into(),
        );
    }
    if samples.is_empty() {
        return Err("No microphone samples arrived; check the selected device and Windows microphone permissions.".into());
    }
    if is_effectively_silent(stats) {
        return Err(format!(
            "The selected microphone produced effectively silent audio (RMS {:.6}, peak {:.6}); check mute, input level, Windows microphone privacy, or select a different device. No command was routed.",
            stats.rms, stats.peak
        ));
    }
    write_temp_wav(&samples, sample_rate)
        .ok_or_else(|| "Could not resample or write the temporary microphone WAV.".to_string())
}

fn select_input_device(host: &cpal::Host) -> Result<cpal::Device, String> {
    if let Some(requested_name) = std::env::var_os("VOICEOPERATOR_INPUT_DEVICE") {
        let requested_name = requested_name.to_string_lossy();
        let devices = host
            .input_devices()
            .map_err(|error| format!("Could not enumerate microphone devices: {error}"))?;
        for device in devices {
            if device.to_string().eq_ignore_ascii_case(&requested_name) {
                return Ok(device);
            }
        }
        return Err(format!(
            "Requested microphone {requested_name:?} was not found. Run --audio-info to list available devices; no fallback device was selected."
        ));
    }
    host.default_input_device().ok_or_else(|| {
        "No system-default microphone is available. Run --audio-info and set VOICEOPERATOR_INPUT_DEVICE to an exact listed device name.".into()
    })
}

fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut producer: rtrb::Producer<f32>,
    channels: usize,
    dropped_frames: Arc<AtomicU64>,
    stream_errors: Arc<AtomicU64>,
    xrun_errors: Arc<AtomicU64>,
    first_error_kind: Arc<AtomicU8>,
    callback_metrics: Arc<CallbackMetrics>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let started = Instant::now();
            let frames = data.len() / channels;
            callback_metrics.record_buffer(frames);
            for frame in data.chunks_exact(channels) {
                let mono = downmix_frame(frame).unwrap_or_default();
                if producer.push(mono).is_err() {
                    dropped_frames.fetch_add(1, Ordering::Relaxed);
                }
            }
            callback_metrics.record_duration(started.elapsed());
        },
        move |error| {
            stream_errors.fetch_add(1, Ordering::Relaxed);
            let kind = error.kind();
            if kind == cpal::ErrorKind::Xrun {
                xrun_errors.fetch_add(1, Ordering::Relaxed);
            }
            let code = match kind {
                cpal::ErrorKind::Xrun => 1,
                cpal::ErrorKind::RealtimeDenied => 2,
                _ => 3,
            };
            let _ =
                first_error_kind.compare_exchange(0, code, Ordering::Relaxed, Ordering::Relaxed);
        },
        None,
    )
}

struct CallbackMetrics {
    count: AtomicU64,
    min_frames: AtomicUsize,
    max_frames: AtomicUsize,
    max_duration_ns: AtomicU64,
}

impl Default for CallbackMetrics {
    fn default() -> Self {
        Self {
            count: AtomicU64::new(0),
            min_frames: AtomicUsize::new(usize::MAX),
            max_frames: AtomicUsize::new(0),
            max_duration_ns: AtomicU64::new(0),
        }
    }
}

impl CallbackMetrics {
    fn record_buffer(&self, frames: usize) {
        self.count.fetch_add(1, Ordering::Relaxed);
        if frames > 0 {
            self.min_frames.fetch_min(frames, Ordering::Relaxed);
        }
        self.max_frames.fetch_max(frames, Ordering::Relaxed);
    }

    fn record_duration(&self, duration: Duration) {
        let nanos = duration.as_nanos().min(u128::from(u64::MAX)) as u64;
        self.max_duration_ns.fetch_max(nanos, Ordering::Relaxed);
    }
}

fn write_temp_wav(samples: &[f32], sample_rate: u32) -> Option<PathBuf> {
    let asr_samples = resample_to_16khz(samples, sample_rate).ok()?;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("voiceoperator-{}-{unique}.wav", std::process::id()));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = match hound::WavWriter::create(&path, spec) {
        Ok(writer) => writer,
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            return None;
        }
    };
    for sample in &asr_samples {
        if writer
            .write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
            .is_err()
        {
            drop(writer);
            let _ = std::fs::remove_file(&path);
            return None;
        }
    }
    if writer.finalize().is_err() {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    println!(
        "Prepared {} mono samples at 16000 Hz for ASR (source rate {sample_rate} Hz).",
        asr_samples.len()
    );
    Some(path)
}

fn downmix_frame<T>(frame: &[T]) -> Option<f32>
where
    T: Sample,
    f32: FromSample<T>,
{
    if frame.is_empty() {
        return None;
    }
    let mono = frame
        .iter()
        .map(|sample| f32::from_sample(*sample))
        .sum::<f32>()
        / frame.len() as f32;
    Some(if mono.is_finite() {
        mono.clamp(-1.0, 1.0)
    } else {
        0.0
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SignalStats {
    count: usize,
    rms: f64,
    peak: f32,
}

fn signal_stats(samples: &[f32]) -> SignalStats {
    let (sum_squares, peak) = samples
        .iter()
        .fold((0.0f64, 0.0f32), |(sum, peak), &sample| {
            let sample = if sample.is_finite() { sample } else { 0.0 };
            (
                sum + f64::from(sample) * f64::from(sample),
                peak.max(sample.abs()),
            )
        });
    SignalStats {
        count: samples.len(),
        rms: if samples.is_empty() {
            0.0
        } else {
            (sum_squares / samples.len() as f64).sqrt()
        },
        peak,
    }
}

fn is_effectively_silent(stats: SignalStats) -> bool {
    stats.count == 0 || stats.rms < f64::from(MIN_CAPTURE_RMS) || stats.peak < MIN_CAPTURE_PEAK
}

fn peak_amplitude(samples: &[f32]) -> f32 {
    signal_stats(samples).peak
}

fn resample_to_16khz(input: &[f32], source_rate: u32) -> Result<Vec<f32>, &'static str> {
    const TARGET_RATE: usize = 16_000;
    const TAPS: isize = 32;
    const PHASES: usize = 256;
    if source_rate == 0 {
        return Err("sample rate cannot be zero");
    }
    if source_rate as usize == TARGET_RATE {
        return Ok(input.to_vec());
    }
    let output_len = input
        .len()
        .checked_mul(TARGET_RATE)
        .and_then(|count| count.checked_add(source_rate as usize / 2))
        .ok_or("resampled length overflow")?
        / source_rate as usize;
    let ratio = TARGET_RATE as f64 / source_rate as f64;
    let cutoff = ratio.min(1.0) * 0.94;
    let mut kernels = Vec::with_capacity(PHASES);
    for phase in 0..PHASES {
        let fraction = phase as f64 / PHASES as f64;
        let mut kernel = Vec::with_capacity(TAPS as usize);
        let mut total = 0.0;
        for tap in 0..TAPS {
            let offset = tap - (TAPS / 2 - 1);
            let distance = offset as f64 - fraction;
            let argument = cutoff * distance;
            let sinc = if argument.abs() < 1.0e-12 {
                1.0
            } else {
                (std::f64::consts::PI * argument).sin() / (std::f64::consts::PI * argument)
            };
            let window = if distance.abs() <= TAPS as f64 / 2.0 {
                0.54 + 0.46 * (std::f64::consts::PI * distance / (TAPS as f64 / 2.0)).cos()
            } else {
                0.0
            };
            let coefficient = cutoff * sinc * window;
            kernel.push(coefficient);
            total += coefficient;
        }
        if total.abs() > f64::EPSILON {
            for coefficient in &mut kernel {
                *coefficient /= total;
            }
        }
        kernels.push(kernel);
    }
    let mut output = Vec::with_capacity(output_len);
    for output_index in 0..output_len {
        let position_numerator = output_index
            .checked_mul(source_rate as usize)
            .ok_or("resampler position overflow")?;
        let base = position_numerator / TARGET_RATE;
        let fraction = (position_numerator % TARGET_RATE) as f64 / TARGET_RATE as f64;
        let phase = ((fraction * PHASES as f64) as usize).min(PHASES - 1);
        let mut value = 0.0f64;
        for (tap_index, coefficient) in kernels[phase].iter().enumerate() {
            let source_index = base as isize + tap_index as isize - (TAPS / 2 - 1);
            if source_index >= 0 && (source_index as usize) < input.len() {
                value += input[source_index as usize] as f64 * coefficient;
            }
        }
        output.push(value as f32);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_capacity_covers_max_capture_duration() {
        let frames = 48_000usize
            .checked_mul(MAX_RECORDING_DURATION.as_secs() as usize)
            .unwrap();
        let (mut producer, mut consumer) = RingBuffer::new(frames);
        assert!(producer.push(0.25).is_ok());
        assert_eq!(consumer.pop(), Ok(0.25));
    }

    #[test]
    fn bounded_ring_reports_exact_overflow_and_preserves_fifo_order() {
        let (mut producer, mut consumer) = RingBuffer::<u64>::new(2);
        assert_eq!(producer.push(10), Ok(()));
        assert_eq!(producer.push(11), Ok(()));
        assert!(matches!(producer.push(12), Err(rtrb::PushError::Full(12))));
        assert_eq!(consumer.pop(), Ok(10));
        assert_eq!(producer.push(12), Ok(()));
        assert_eq!(consumer.pop(), Ok(11));
        assert_eq!(consumer.pop(), Ok(12));
    }

    #[test]
    fn concurrent_ring_transfer_preserves_every_sample_in_order() {
        const SAMPLE_COUNT: u64 = 100_000;
        let (mut producer, mut consumer) = RingBuffer::<u64>::new(257);
        let producer_thread = std::thread::spawn(move || {
            for sample in 0..SAMPLE_COUNT {
                let mut pending = sample;
                loop {
                    match producer.push(pending) {
                        Ok(()) => break,
                        Err(rtrb::PushError::Full(returned)) => {
                            pending = returned;
                            std::thread::yield_now();
                        }
                    }
                }
            }
            drop(producer);
        });

        for expected in 0..SAMPLE_COUNT {
            let received = loop {
                match consumer.pop() {
                    Ok(sample) => break sample,
                    Err(_) => std::thread::yield_now(),
                }
            };
            assert_eq!(received, expected);
        }
        producer_thread.join().unwrap();
        assert!(consumer.pop().is_err());
    }

    #[test]
    fn stopped_producer_leaves_queued_samples_available_to_drain() {
        let (mut producer, mut consumer) = RingBuffer::<u64>::new(4);
        for sample in 0..4 {
            assert_eq!(producer.push(sample), Ok(()));
        }
        drop(producer);
        assert_eq!(
            (0..4).map(|_| consumer.pop().unwrap()).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        assert!(consumer.pop().is_err());
    }

    #[test]
    fn callback_metrics_track_buffer_range_and_longest_duration() {
        let metrics = CallbackMetrics::default();
        metrics.record_buffer(128);
        metrics.record_duration(Duration::from_micros(40));
        metrics.record_buffer(480);
        metrics.record_duration(Duration::from_micros(60));
        assert_eq!(metrics.count.load(Ordering::Relaxed), 2);
        assert_eq!(metrics.min_frames.load(Ordering::Relaxed), 128);
        assert_eq!(metrics.max_frames.load(Ordering::Relaxed), 480);
        assert_eq!(metrics.max_duration_ns.load(Ordering::Relaxed), 60_000);
    }

    #[test]
    fn temp_recording_path_is_unique_and_outside_project_data() {
        let first = write_temp_wav(&[0.0, 0.25, -0.25], 16_000).unwrap();
        let second = write_temp_wav(&[0.0], 16_000).unwrap();
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(std::env::temp_dir().as_path()));
        let reader = hound::WavReader::open(&first).unwrap();
        assert_eq!(reader.spec().sample_rate, 16_000);
        assert_eq!(reader.spec().channels, 1);
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
    }

    #[test]
    fn sample_conversion_and_channel_downmix_cover_integer_and_float_inputs() {
        assert!((downmix_frame(&[0.25f32, 0.75]).unwrap() - 0.5).abs() < 1e-6);
        assert!((downmix_frame(&[0i16, i16::MAX]).unwrap() - 0.5).abs() < 0.01);
        assert!((downmix_frame(&[0u16, u16::MAX]).unwrap()).abs() < 0.01);
        assert!((downmix_frame(&[0.0f64, 1.0]).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(downmix_frame(&[f32::NAN, f32::INFINITY]).unwrap(), 0.0);
        assert_eq!(downmix_frame(&[2.0f32]).unwrap(), 1.0);
        assert_eq!(downmix_frame::<f32>(&[]), None);
    }

    #[test]
    fn signal_diagnostics_report_sample_count_rms_and_peak() {
        let stats = signal_stats(&[0.25, -0.25, 0.0, f32::NAN]);
        assert_eq!(stats.count, 4);
        assert!((stats.rms - (0.03125f64).sqrt()).abs() < 1e-6);
        assert!((stats.peak - 0.25).abs() < 1e-6);
        assert_eq!(
            signal_stats(&[]),
            SignalStats {
                count: 0,
                rms: 0.0,
                peak: 0.0
            }
        );
        assert!(is_effectively_silent(signal_stats(&[0.0; 160])));
        assert!(is_effectively_silent(signal_stats(&[0.002; 160])));
        assert!(!is_effectively_silent(signal_stats(&[0.05, -0.04, 0.02])));
    }

    #[test]
    fn resampler_handles_common_rates_and_preserves_constant_level() {
        for rate in [8_000, 16_000, 44_100, 48_000, 96_000] {
            let input = vec![0.25f32; rate as usize / 2];
            let output = resample_to_16khz(&input, rate).unwrap();
            assert_eq!(output.len(), 8_000, "{rate} Hz");
            assert!(
                output[100..output.len() - 100]
                    .iter()
                    .all(|sample| (*sample - 0.25).abs() < 0.01)
            );
        }
        assert!(resample_to_16khz(&[0.0], 0).is_err());
    }

    #[test]
    fn resampler_preserves_tone_level_duration_and_frequency_content() {
        let rate = 48_000usize;
        let frequency = 440.0f64;
        let input = (0..rate)
            .map(|index| {
                (std::f64::consts::TAU * frequency * index as f64 / rate as f64).sin() as f32 * 0.25
            })
            .collect::<Vec<_>>();
        let output = resample_to_16khz(&input, rate as u32).unwrap();
        assert_eq!(output.len(), 16_000);
        let stats = signal_stats(&output[128..output.len() - 128]);
        assert!((stats.rms - 0.25 / 2.0f64.sqrt()).abs() < 0.01, "{stats:?}");
        let measured = &output[128..output.len() - 128];
        let positive_crossings = measured
            .windows(2)
            .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
            .count();
        let measured_hz = positive_crossings as f64 * 16_000.0 / measured.len() as f64;
        assert!(
            (measured_hz - frequency).abs() < 2.0,
            "measured {measured_hz} Hz"
        );
    }

    #[test]
    fn resampled_wav_is_mono_16khz_with_expected_duration_and_nonzero_pcm() {
        let input = (0..48_000)
            .map(|index| (std::f32::consts::TAU * 330.0 * index as f32 / 48_000.0).sin() * 0.2)
            .collect::<Vec<_>>();
        let path = write_temp_wav(&input, 48_000).unwrap();
        let mut reader = hound::WavReader::open(&path).unwrap();
        let spec = reader.spec();
        assert_eq!(spec.channels, 1);
        assert_eq!(spec.sample_rate, 16_000);
        assert_eq!(spec.bits_per_sample, 16);
        let pcm = reader
            .samples::<i16>()
            .map(Result::unwrap)
            .collect::<Vec<_>>();
        assert_eq!(pcm.len(), 16_000);
        assert!(pcm.iter().any(|sample| *sample != 0));
        let round_trip = pcm
            .iter()
            .map(|sample| *sample as f32 / i16::MAX as f32)
            .collect::<Vec<_>>();
        let stats = signal_stats(&round_trip[128..round_trip.len() - 128]);
        assert!((stats.rms - 0.2 / 2.0f64.sqrt()).abs() < 0.01, "{stats:?}");
        let _ = std::fs::remove_file(path);
    }
}
