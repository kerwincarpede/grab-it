use std::{
    path::Path,
    ptr::{self, NonNull},
    slice,
    sync::mpsc,
    time::{Duration, Instant},
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::{
    AllocAnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMBlockBuffer, CMSampleBuffer, CMTime,
    kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
};
use objc2_foundation::{
    NSArray, NSError, NSObject, NSObjectProtocol, NSOperatingSystemVersion, NSProcessInfo,
};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamOutput, SCStreamOutputType, SCWindow,
};

use super::{Gaps, START_TIMEOUT, SharedSink, Sink, interleave_planes, lock};

const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

pub fn available() -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: 13,
        minorVersion: 0,
        patchVersion: 0,
    })
}

struct Handed<T>(T);

unsafe impl<T> Send for Handed<T> {}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "GrabItSystemSoundOutput"]
    #[ivars = SharedSink]
    struct SoundOutput;

    unsafe impl NSObjectProtocol for SoundOutput {}

    unsafe impl SCStreamOutput for SoundOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn stream_did_output_sample_buffer_of_type(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind != SCStreamOutputType::Audio {
                return;
            }
            let at = Instant::now();
            if let Some(samples) = unsafe { samples_of(sample_buffer) } {
                lock(self.ivars()).push(&samples, at);
            }
        }
    }

    unsafe impl SCStreamDelegate for SoundOutput {
        #[unsafe(method(stream:didStopWithError:))]
        unsafe fn stream_did_stop_with_error(&self, _stream: &SCStream, error: &NSError) {
            eprintln!(
                "Grab-it: the system sound stopped: {}",
                error.localizedDescription()
            );
            lock(self.ivars())
                .lost
                .get_or_insert_with(|| "macOS stopped sending it".to_owned());
        }
    }
);

impl SoundOutput {
    fn new(sink: SharedSink) -> Retained<Self> {
        let this = Self::alloc().set_ivars(sink);
        unsafe { msg_send![super(this), init] }
    }
}

unsafe fn samples_of(sample_buffer: &CMSampleBuffer) -> Option<Vec<i16>> {
    let mut needed = 0usize;
    let status = unsafe {
        sample_buffer.audio_buffer_list_with_retained_block_buffer(
            &mut needed,
            ptr::null_mut(),
            0,
            None,
            None,
            0,
            ptr::null_mut(),
        )
    };
    if status != 0 || needed < size_of::<AudioBufferList>() {
        return None;
    }
    let mut storage = vec![0u64; needed.div_ceil(size_of::<u64>())];
    let list = storage.as_mut_ptr().cast::<AudioBufferList>();
    let mut block: *mut CMBlockBuffer = ptr::null_mut();
    let status = unsafe {
        sample_buffer.audio_buffer_list_with_retained_block_buffer(
            ptr::null_mut(),
            list,
            needed,
            None,
            None,
            kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
            &mut block,
        )
    };
    let _block = NonNull::new(block).map(|block| unsafe { CFRetained::from_raw(block) });
    if status != 0 {
        return None;
    }
    let buffers: &[AudioBuffer] = unsafe {
        let count = (*list).mNumberBuffers as usize;
        slice::from_raw_parts((&raw const (*list).mBuffers).cast::<AudioBuffer>(), count)
    };
    let planes: Vec<(&[f32], usize)> = buffers
        .iter()
        .map(|buffer| {
            let samples: &[f32] = if buffer.mData.is_null() {
                &[]
            } else {
                unsafe {
                    slice::from_raw_parts(
                        buffer.mData.cast::<f32>(),
                        buffer.mDataByteSize as usize / size_of::<f32>(),
                    )
                }
            };
            (samples, buffer.mNumberChannels.max(1) as usize)
        })
        .collect();
    Some(interleave_planes(&planes, usize::from(CHANNELS)))
}

fn error_text(error: *mut NSError) -> Option<String> {
    unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string())
}

pub struct Stream {
    stream: Retained<SCStream>,
    _output: Retained<SoundOutput>,
    _queue: DispatchRetained<DispatchQueue>,
}

impl Stream {
    pub fn start(wav: &Path) -> Result<(Self, SharedSink), String> {
        if !available() {
            return Err("recording the system sound needs macOS 13 or later".to_owned());
        }
        let display = main_display()?;
        let sink = Sink::create(wav, CHANNELS, RATE, Gaps::Fill)?;
        unsafe {
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &display,
                &NSArray::<SCWindow>::new(),
            );
            let config = SCStreamConfiguration::new();
            config.setCapturesAudio(true);
            config.setSampleRate(RATE as isize);
            config.setChannelCount(CHANNELS as isize);
            config.setExcludesCurrentProcessAudio(true);
            config.setWidth(2);
            config.setHeight(2);
            config.setMinimumFrameInterval(CMTime::new(1, 1));
            config.setQueueDepth(3);
            let output = SoundOutput::new(SharedSink::clone(&sink));
            let delegate = ProtocolObject::<dyn SCStreamDelegate>::from_ref(&*output);
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(delegate),
            );
            let queue = DispatchQueue::new("grab-it-system-sound", DispatchQueueAttr::SERIAL);
            let protocol = ProtocolObject::<dyn SCStreamOutput>::from_ref(&*output);
            for kind in [SCStreamOutputType::Audio, SCStreamOutputType::Screen] {
                stream
                    .addStreamOutput_type_sampleHandlerQueue_error(protocol, kind, Some(&*queue))
                    .map_err(|err| {
                        format!(
                            "could not record the system sound: {}",
                            err.localizedDescription()
                        )
                    })?;
            }

            let (started_tx, started_rx) = mpsc::channel::<Option<String>>();
            let handler = RcBlock::new(move |error: *mut NSError| {
                let _ = started_tx.send(error_text(error));
            });
            stream.startCaptureWithCompletionHandler(Some(&*handler));
            let started = Self {
                stream,
                _output: output,
                _queue: queue,
            };
            match started_rx.recv_timeout(START_TIMEOUT) {
                Ok(None) => Ok((started, sink)),
                Ok(Some(err)) => Err(format!("could not record the system sound: {err}")),
                Err(_) => Err("the system sound did not start".to_owned()),
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let (stopped_tx, stopped_rx) = mpsc::channel::<()>();
        let handler = RcBlock::new(move |_error: *mut NSError| {
            let _ = stopped_tx.send(());
        });
        unsafe {
            self.stream
                .stopCaptureWithCompletionHandler(Some(&*handler))
        };
        let _ = stopped_rx.recv_timeout(STOP_TIMEOUT);
    }
}

fn main_display() -> Result<Retained<SCDisplay>, String> {
    let (content_tx, content_rx) =
        mpsc::channel::<Result<Handed<Retained<SCShareableContent>>, String>>();
    let handler = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let content = unsafe { Retained::retain(content) };
            let _ = content_tx.send(match content {
                Some(content) => Ok(Handed(content)),
                None => {
                    Err(error_text(error).unwrap_or_else(|| "no screens to capture".to_owned()))
                }
            });
        },
    );
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
    let content = match content_rx.recv_timeout(START_TIMEOUT) {
        Ok(Ok(Handed(content))) => content,
        Ok(Err(err)) => return Err(format!("could not record the system sound: {err}")),
        Err(_) => return Err("the system sound did not start".to_owned()),
    };
    let displays = unsafe { content.displays() };
    displays
        .firstObject()
        .ok_or_else(|| "could not record the system sound: there is no display".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSString;

    #[test]
    fn sound_that_macos_stops_is_lost() {
        let dir = tempfile::tempdir().unwrap();
        let sink =
            Sink::create(&dir.path().join("system.wav"), CHANNELS, RATE, Gaps::Fill).unwrap();
        let output = SoundOutput::new(SharedSink::clone(&sink));
        let now = Instant::now();
        lock(&sink).push(&[1; 200], now);
        assert_eq!(lock(&sink).lost(now), None);
        let error = NSError::new(-3815, &NSString::from_str("com.apple.ScreenCaptureKit"));
        let stream = NSObject::new();
        let _: () = unsafe { msg_send![&output, stream: &*stream, didStopWithError: &*error] };
        assert!(lock(&sink).lost(now).is_some());
    }
}
