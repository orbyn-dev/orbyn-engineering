use std::sync::{Arc, Mutex, mpsc};

use tempfile::tempdir;

use super::*;
use crate::live::{LiveTalkerBackend, LiveTalkerConfig, LocalHybridBackend};
use crate::playback::{MemoryAudioOutputSink, NoopAudioOutputSink, pcm16_le_to_f32};
use crate::tts::FakeTtsEngine;

struct ScriptedSynth {
    sr: u32,
    chunks: Vec<Vec<f32>>,
    fail_first: bool,
    gate: Option<Mutex<mpsc::Receiver<()>>>,
    done: Option<Mutex<Option<mpsc::SyncSender<usize>>>>,
}

impl ScriptedSynth {
    fn gated(
        chunks: Vec<Vec<f32>>,
        sr: u32,
    ) -> (Arc<Self>, mpsc::SyncSender<()>, mpsc::Receiver<usize>) {
        let ((gtx, grx), (dtx, drx)) = (mpsc::sync_channel(1), mpsc::sync_channel(1));
        let s = Self {
            sr,
            chunks,
            fail_first: false,
            gate: Some(Mutex::new(grx)),
            done: Some(Mutex::new(Some(dtx))),
        };
        (Arc::new(s), gtx, drx)
    }

    fn simple(
        chunks: Vec<Vec<f32>>,
        fail_first: bool,
        done: Option<mpsc::SyncSender<usize>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            sr: PLAYBACK_SAMPLE_RATE_HZ,
            chunks,
            fail_first,
            gate: None,
            done: done.map(|tx| Mutex::new(Some(tx))),
        })
    }
}

impl NeuralTtsSynthesizer for ScriptedSynth {
    fn synthesize_chunks(
        &self,
        _: &str,
        _: Option<&str>,
        _: f32,
        on_chunk: &mut dyn FnMut(&[f32], u32) -> bool,
    ) -> VoiceResult<()> {
        if self.fail_first {
            return Err(VoiceError::Tts("simulated first-chunk failure".into()));
        }
        let mut count = 0;
        for (idx, chunk) in self.chunks.iter().enumerate() {
            if idx == 1
                && let Some(ref g) = self.gate
                && let Ok(rx) = g.lock()
            {
                let _ = rx.recv();
            }
            count += 1;
            if !on_chunk(chunk, self.sr) {
                break;
            }
        }
        if let Some(ref d) = self.done
            && let Ok(mut s) = d.lock()
            && let Some(tx) = s.take()
        {
            let _ = tx.send(count);
        }
        Ok(())
    }
}

#[tokio::test]
async fn neural_tts_streams_in_order_and_syncs_speaking_state_for_aec() {
    let chunks = vec![vec![0.25; 320], vec![0.5; 320], vec![-0.25; 320]];
    let (synth, gate_tx, done_rx) = ScriptedSynth::gated(chunks, 16_000);
    let sink = Arc::new(MemoryAudioOutputSink::new());
    let engine = Arc::new(LocalNeuralTtsEngine::new(synth, sink.clone()));
    assert!(engine.is_available() && engine.supports_completion_callbacks());
    let comp_rx = engine.subscribe_completion().unwrap();
    let before = *comp_rx.borrow();

    let mut hybrid = LocalHybridBackend::new(engine.clone());
    let cfg = LiveTalkerConfig {
        hardware_aec: true,
        ..Default::default()
    };
    let _rx = hybrid.connect(cfg).await.unwrap();
    hybrid
        .speak_assistant("Streaming neural speech", true)
        .unwrap();
    assert!(engine.is_speaking() && hybrid.is_assistant_speaking());
    assert_eq!(sink.buffered_samples(), 480);

    gate_tx.send(()).unwrap();
    assert_eq!(done_rx.recv().unwrap(), 3);
    assert_eq!(sink.buffered_samples(), 1440);
    assert!(engine.is_speaking() && hybrid.is_assistant_speaking());
    assert_eq!(*comp_rx.borrow(), before);

    let raw = sink.enqueued_chunks();
    assert_eq!(raw.len(), 3);
    assert!((pcm16_le_to_f32(&raw[0].0)[10] - 0.25).abs() < 0.01);
    assert!((pcm16_le_to_f32(&raw[1].0)[10] - 0.5).abs() < 0.01);
    assert!((pcm16_le_to_f32(&raw[2].0)[10] + 0.25).abs() < 0.01);

    let _ = sink.drain_samples(480);
    assert!(engine.is_speaking() && hybrid.is_assistant_speaking());
    let _ = sink.drain_samples(960);
    assert!(!engine.is_speaking() && !hybrid.is_assistant_speaking());
    assert_eq!(*comp_rx.borrow(), before + 1);
}

#[test]
fn neural_tts_barge_in_stop_pause_resume_and_noop_sink() {
    let chunks = vec![vec![0.3; 480], vec![0.4; 480], vec![0.5; 480]];
    let (synth, gate_tx, done_rx) = ScriptedSynth::gated(chunks.clone(), PLAYBACK_SAMPLE_RATE_HZ);
    let sink = Arc::new(MemoryAudioOutputSink::new());
    let engine = LocalNeuralTtsEngine::new(synth, sink.clone());
    let comp_rx = engine.subscribe_completion().unwrap();
    let before = *comp_rx.borrow();
    engine.speak("Interrupt me", Some("en-US")).unwrap();
    assert!(engine.is_speaking() && sink.buffered_samples() == 480);
    engine.stop().unwrap();
    assert!(!engine.is_speaking() && !engine.is_paused());
    assert!(sink.buffered_samples() == 0 && sink.clear_count() >= 1);
    assert_eq!(*comp_rx.borrow(), before + 1);
    gate_tx.send(()).unwrap();
    assert!(done_rx.recv().unwrap() < 3 && sink.buffered_samples() == 0);

    let (s2, g2, d2) = ScriptedSynth::gated(chunks, PLAYBACK_SAMPLE_RATE_HZ);
    let sink2 = Arc::new(MemoryAudioOutputSink::new());
    let eng2 = LocalNeuralTtsEngine::new(s2, sink2.clone());
    assert!(!eng2.pause().unwrap() && !eng2.resume().unwrap());
    eng2.speak("Pause and resume", None).unwrap();
    assert!(eng2.pause().unwrap() && !eng2.pause().unwrap());
    assert!(eng2.is_paused() && eng2.is_speaking() && sink2.is_paused());
    g2.send(()).unwrap();
    assert!(eng2.resume().unwrap() && !eng2.resume().unwrap());
    assert!(!eng2.is_paused() && !sink2.is_paused());
    assert_eq!((d2.recv().unwrap(), sink2.buffered_samples()), (3, 1440));
    let _ = sink2.drain_samples(1440);
    assert!(!eng2.is_speaking() && !eng2.is_paused());

    let c3 = vec![vec![0.1; 480], vec![0.2; 480]];
    let (s3, g3, d3) = ScriptedSynth::gated(c3, PLAYBACK_SAMPLE_RATE_HZ);
    let sink3 = Arc::new(MemoryAudioOutputSink::new());
    let eng3 = LocalNeuralTtsEngine::new(s3, sink3.clone());
    eng3.speak("Stop paused", None).unwrap();
    assert!(eng3.pause().unwrap());
    g3.send(()).unwrap();
    eng3.stop().unwrap();
    let _ = d3.recv().unwrap();
    assert!(!eng3.is_speaking() && !eng3.is_paused() && sink3.buffered_samples() == 0);

    let (dtx, drx) = mpsc::sync_channel(1);
    let ns = ScriptedSynth::simple(vec![vec![0.2; 240]], false, Some(dtx));
    let noop = LocalNeuralTtsEngine::new(ns, Arc::new(NoopAudioOutputSink));
    let mut rx = noop.subscribe_completion().unwrap();
    let before_noop = *rx.borrow();
    noop.speak("Headless", None).unwrap();
    assert_eq!(drx.recv().unwrap(), 1);
    let _ = rx.borrow_and_update();
    assert!(!noop.is_speaking() && *rx.borrow() > before_noop);
}

#[test]
fn fallback_tts_engine_and_pack_discovery_cover_all_paths() {
    let fb1 = Arc::new(FakeTtsEngine::new());
    let absent = FallbackTtsEngine::new(None, fb1.clone());
    assert!(!absent.has_neural_primary() && absent.is_available());
    absent.speak("Hello fallback", Some("en-US")).unwrap();
    assert!(!absent.is_using_neural_primary() && absent.is_speaking());
    assert!(absent.pause().unwrap() && absent.is_paused() && absent.resume().unwrap());
    assert_eq!(fb1.spoken_texts(), vec!["Hello fallback"]);
    absent.stop().unwrap();
    assert!(!absent.is_speaking());

    let fb2 = Arc::new(FakeTtsEngine::new());
    let fs = ScriptedSynth::simple(Vec::new(), true, None);
    let failing = Arc::new(LocalNeuralTtsEngine::new(
        fs,
        Arc::new(MemoryAudioOutputSink::new()),
    ));
    let composite = FallbackTtsEngine::new(Some(failing), fb2.clone());
    composite
        .speak_with_options("Recover", Some("en-US"), Some(1.1), Some("alloy"))
        .unwrap();
    assert!(!composite.is_using_neural_primary() && composite.is_speaking());
    assert_eq!(fb2.spoken_texts(), vec!["Recover"]);
    fb2.finish_speaking();
    assert!(!composite.is_speaking());

    let sink = Arc::new(MemoryAudioOutputSink::new());
    let fb3 = Arc::new(FakeTtsEngine::new());
    let hs = ScriptedSynth::simple(vec![vec![0.25; 480]], false, None);
    let ok = FallbackTtsEngine::new(
        Some(Arc::new(LocalNeuralTtsEngine::new(hs, sink.clone()))),
        fb3.clone(),
    );
    ok.speak("Spoken neurally", Some("en-US")).unwrap();
    assert!(ok.is_using_neural_primary() && ok.is_speaking() && fb3.spoken_texts().is_empty());
    ok.stop().unwrap();
    assert!(!ok.is_speaking() && sink.buffered_samples() == 0);

    let dir = tempdir().unwrap();
    let resolver =
        ModelDirResolver::with_overrides(Some(dir.path().to_path_buf()), None, None, None);
    assert!(!FallbackTtsEngine::discover_local(&resolver, None, fb3).has_neural_primary());

    let pack = dir.path().join(KOKORO_TTS_PACK_DIR);
    std::fs::create_dir_all(&pack).unwrap();
    std::fs::write(pack.join("model.int8.onnx"), b"fake").unwrap();
    assert!(NeuralTtsPackPaths::from_dir(&pack).is_none());
    std::fs::write(pack.join("tokens.txt"), b"a 1\n").unwrap();
    std::fs::write(pack.join("voices.bin"), b"voices").unwrap();
    std::fs::create_dir_all(pack.join("espeak-ng-data")).unwrap();
    let found = NeuralTtsPackPaths::discover(&resolver).expect("pack");
    assert_eq!(found.model, pack.join("model.int8.onnx"));
    assert_eq!(found.tokens, pack.join("tokens.txt"));
    assert_eq!(found.voices, Some(pack.join("voices.bin")));
    assert_eq!(found.data_dir, Some(pack.join("espeak-ng-data")));
    assert_eq!(parse_speaker_id(None), 0);
    assert_eq!(parse_speaker_id(Some("3")), 3);
    assert_eq!(parse_speaker_id(Some("af_bella")), 1);
    assert_eq!(parse_speaker_id(Some("nova")), 4);
    assert_eq!(parse_speaker_id(Some("unknown")), 0);
}
