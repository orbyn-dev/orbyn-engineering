use std::sync::{Arc, Mutex, mpsc};

use tempfile::tempdir;

use super::*;
use crate::live::{LiveTalkerBackend, LiveTalkerConfig, LocalHybridBackend};
use crate::playback::{MemoryAudioOutputSink, NoopAudioOutputSink, pcm16_le_to_f32};
use crate::tts::FakeTtsEngine;

type GateRx = Mutex<mpsc::Receiver<()>>;
type DoneTx = Mutex<Option<mpsc::SyncSender<usize>>>;

enum Mock {
    Stream(u32, Vec<Vec<f32>>, Option<GateRx>, Option<DoneTx>),
    Fail(bool),
}
impl Mock {
    fn gated(
        c: Vec<Vec<f32>>,
        sr: u32,
    ) -> (Arc<Self>, mpsc::SyncSender<()>, mpsc::Receiver<usize>) {
        let ((gx, gr), (dx, dr)) = (mpsc::sync_channel(1), mpsc::sync_channel(1));
        let (g, d) = (Some(Mutex::new(gr)), Some(Mutex::new(Some(dx))));
        (Arc::new(Self::Stream(sr, c, g, d)), gx, dr)
    }
    fn plain(c: Vec<Vec<f32>>, done: Option<mpsc::SyncSender<usize>>) -> Arc<Self> {
        let d = done.map(|t| Mutex::new(Some(t)));
        Arc::new(Self::Stream(PLAYBACK_SAMPLE_RATE_HZ, c, None, d))
    }
}
impl NeuralTtsSynthesizer for Mock {
    fn synthesize_chunks(
        &self,
        _: &str,
        _: Option<&str>,
        _: f32,
        cb: &mut dyn FnMut(&[f32], u32) -> bool,
    ) -> VoiceResult<()> {
        let Self::Stream(sr, chunks, gate, done) = self else {
            assert!(!matches!(self, Self::Fail(true)), "simulated tts panic");
            return Err(VoiceError::Tts("simulated first-chunk failure".into()));
        };
        let mut n = 0;
        for (i, c) in chunks.iter().enumerate() {
            if i == 1
                && let Some(g) = gate
                && let Ok(rx) = g.lock()
            {
                let _ = rx.recv();
            }
            n += 1;
            if !cb(c, *sr) {
                break;
            }
        }
        if let Some(d) = done
            && let Ok(mut s) = d.lock()
            && let Some(tx) = s.take()
        {
            let _ = tx.send(n);
        }
        Ok(())
    }
}

fn mem(
    s: Arc<dyn NeuralTtsSynthesizer>,
) -> (Arc<LocalNeuralTtsEngine>, Arc<MemoryAudioOutputSink>) {
    let sink = Arc::new(MemoryAudioOutputSink::new());
    (Arc::new(LocalNeuralTtsEngine::new(s, sink.clone())), sink)
}

#[tokio::test]
async fn neural_tts_streams_in_order_syncs_aec_and_completes_on_noop_sink() {
    let data = vec![vec![0.25; 320], vec![0.5; 320], vec![-0.25; 320]];
    let (synth, gx, dr) = Mock::gated(data, 16_000);
    let (e, s) = mem(synth);
    assert!(e.is_available() && e.supports_completion_callbacks());
    let mut rx = e.subscribe_completion().unwrap();
    let b = *rx.borrow();
    let mut h = LocalHybridBackend::new(e.clone());
    let cfg = LiveTalkerConfig {
        hardware_aec: true,
        ..Default::default()
    };
    let _ev = h.connect(cfg).await.unwrap();
    h.speak_assistant("Streaming neural speech", true).unwrap();
    assert!(e.is_speaking() && h.is_assistant_speaking() && s.buffered_samples() == 480);

    gx.send(()).unwrap();
    assert_eq!(
        (dr.recv().unwrap(), s.buffered_samples(), *rx.borrow()),
        (3, 1440, b)
    );
    assert!(e.is_speaking() && h.is_assistant_speaking());
    let raw = s.enqueued_chunks();
    assert_eq!(raw.len(), 3);
    for (i, w) in [0.25_f32, 0.5, -0.25].into_iter().enumerate() {
        assert!((pcm16_le_to_f32(&raw[i].0)[10] - w).abs() < 0.01);
    }

    let _ = s.drain_samples(480);
    assert!(e.is_speaking() && h.is_assistant_speaking());
    let _ = s.drain_samples(960);
    rx.changed().await.expect("drain notifier wakes watch");
    assert!(!e.is_speaking() && !h.is_assistant_speaking() && *rx.borrow() == b + 1);

    let (dx, dr) = mpsc::sync_channel(1);
    let ns = Mock::plain(vec![vec![0.2; 240]], Some(dx));
    let noop = LocalNeuralTtsEngine::new(ns, Arc::new(NoopAudioOutputSink));
    let mut nrx = noop.subscribe_completion().unwrap();
    let nb = *nrx.borrow();
    noop.speak("Headless", None).unwrap();
    assert_eq!(dr.recv().unwrap(), 1);
    if *nrx.borrow() == nb {
        nrx.changed().await.expect("noop completion watch");
    }
    assert!(!noop.is_speaking() && *nrx.borrow() > nb);
}

#[tokio::test]
async fn neural_tts_barge_in_stop_pause_resume_and_panic_unwind() {
    let cs = vec![vec![0.3; 480], vec![0.4; 480], vec![0.5; 480]];
    let (m1, g1, d1) = Mock::gated(cs.clone(), PLAYBACK_SAMPLE_RATE_HZ);
    let (e1, s1) = mem(m1);
    let rx = e1.subscribe_completion().unwrap();
    let b = *rx.borrow();
    e1.speak("Interrupt me", Some("en-US")).unwrap();
    assert!(e1.is_speaking() && s1.buffered_samples() == 480);
    e1.stop().unwrap();
    assert!(!e1.is_speaking() && !e1.is_paused() && s1.buffered_samples() == 0);
    assert!(s1.clear_count() >= 1 && *rx.borrow() == b + 1);
    g1.send(()).unwrap();
    assert!(d1.recv().unwrap() < 3 && s1.buffered_samples() == 0);

    let (m2, g2, d2) = Mock::gated(cs, PLAYBACK_SAMPLE_RATE_HZ);
    let (e2, s2) = mem(m2);
    assert!(!e2.pause().unwrap() && !e2.resume().unwrap());
    let mut resumed = e2.subscribe_completion().unwrap();
    let before = *resumed.borrow();
    e2.speak("Pause and resume", None).unwrap();
    assert!(e2.pause().unwrap() && !e2.pause().unwrap() && e2.is_paused() && s2.is_paused());
    g2.send(()).unwrap();
    assert!(e2.resume().unwrap() && !e2.resume().unwrap() && !e2.is_paused());
    assert_eq!((d2.recv().unwrap(), s2.buffered_samples()), (3, 1440));
    assert_eq!(*resumed.borrow(), before);
    let _ = s2.drain_samples(1440);
    // The mock reports its chunk count before the worker drops its synthesis guard.
    tokio::time::timeout(std::time::Duration::from_secs(5), resumed.changed())
        .await
        .expect("resumed playback did not finish after draining")
        .expect("completion sender dropped");
    assert_eq!(*resumed.borrow(), before + 1);
    assert!(!e2.is_speaking() && !e2.is_paused());

    let (m3, g3, d3) = Mock::gated(
        vec![vec![0.1; 480], vec![0.2; 480]],
        PLAYBACK_SAMPLE_RATE_HZ,
    );
    let (e3, s3) = mem(m3);
    e3.speak("Stop paused", None).unwrap();
    assert!(e3.pause().unwrap());
    g3.send(()).unwrap();
    e3.stop().unwrap();
    let _ = d3.recv().unwrap();
    assert!(!e3.is_speaking() && !e3.is_paused() && s3.buffered_samples() == 0);

    let (pe, _) = mem(Arc::new(Mock::Fail(true)));
    assert!(pe.speak("panic", None).is_err() && !pe.is_speaking());
}

#[tokio::test]
async fn fallback_tts_presubscribed_completion_lazy_discover_and_pack_paths() {
    let fb = Arc::new(FakeTtsEngine::new());
    let (fail, _) = mem(Arc::new(Mock::Fail(false)));
    let c = FallbackTtsEngine::new(Some(fail), fb.clone());
    let mut rx = c.subscribe_completion().expect("unified watch");
    let b = *rx.borrow();
    c.speak_with_options("Recover", Some("en-US"), Some(1.1), Some("alloy"))
        .unwrap();
    assert!(!c.is_using_neural_primary() && c.is_speaking() && c.playback_started());
    assert_eq!(
        (fb.spoken_texts(), *rx.borrow()),
        (vec!["Recover".into()], b)
    );
    fb.finish_speaking();
    rx.changed().await.expect("fallback completion propagates");
    assert!(!c.is_speaking() && !c.playback_started() && *rx.borrow() == b + 1);

    let abs = FallbackTtsEngine::new(None, Arc::new(FakeTtsEngine::new()));
    assert!(!abs.has_neural_primary() && abs.is_available());
    abs.speak("Hello", Some("en-US")).unwrap();
    assert!(abs.pause().unwrap() && abs.is_paused() && abs.resume().unwrap());
    abs.stop().unwrap();
    assert!(!abs.is_speaking());

    let fb2 = Arc::new(FakeTtsEngine::new());
    let (ok_e, s) = mem(Mock::plain(vec![vec![0.25; 480]], None));
    let ok = FallbackTtsEngine::new(Some(ok_e), fb2.clone());
    ok.speak("Spoken neurally", Some("en-US")).unwrap();
    assert!(ok.is_using_neural_primary() && ok.is_speaking() && fb2.spoken_texts().is_empty());
    ok.stop().unwrap();
    assert!(!ok.is_speaking() && s.buffered_samples() == 0);

    let dir = tempdir().unwrap();
    let r = ModelDirResolver::with_overrides(Some(dir.path().into()), None, None, None);
    assert!(!FallbackTtsEngine::discover_local(&r, None, fb2.clone()).has_neural_primary());
    let p = dir.path().join(KOKORO_TTS_PACK_DIR);
    std::fs::create_dir_all(p.join("espeak-ng-data")).unwrap();
    std::fs::write(p.join("model.int8.onnx"), b"fake").unwrap();
    assert!(NeuralTtsPackPaths::from_dir(&p).is_none());
    for (f, b) in [("tokens.txt", "a 1\n"), ("voices.bin", "v")] {
        std::fs::write(p.join(f), b).unwrap();
    }
    let lazy = FallbackTtsEngine::discover_local(&r, None, fb2.clone());
    assert!(lazy.has_neural_primary());
    lazy.speak("Lazy fallback", Some("en-US")).unwrap();
    assert!(!lazy.is_using_neural_primary() && fb2.spoken_texts() == vec!["Lazy fallback"]);
    let ids = [None, Some("3"), Some("af_bella"), Some("nova"), Some("?")].map(parse_speaker_id);
    assert_eq!(ids, [0, 3, 1, 4, 0]);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn sherpa_offline_tts_c_abi_struct_layout_matches_header() {
    use sherpa_ffi::{
        SherpaOnnxOfflineTtsConfig as C, SherpaOnnxOfflineTtsKittenModelConfig as Ki,
        SherpaOnnxOfflineTtsKokoroModelConfig as Ko, SherpaOnnxOfflineTtsMatchaModelConfig as Ma,
        SherpaOnnxOfflineTtsModelConfig as M, SherpaOnnxOfflineTtsPocketModelConfig as P,
        SherpaOnnxOfflineTtsSupertonicModelConfig as S, SherpaOnnxOfflineTtsVitsModelConfig as V,
        SherpaOnnxOfflineTtsZipvoiceModelConfig as Z,
    };
    use std::mem::{offset_of as o, size_of as s};
    assert!(s::<V>() == 56 && s::<Ma>() == 56 && s::<Ko>() == 64 && s::<Ki>() == 40);
    assert!(
        s::<Z>() == 64 && s::<P>() == 64 && s::<S>() == 56 && s::<M>() == 416 && s::<C>() == 448
    );
    assert!(o!(P, voice_embedding_cache_capacity) == 56 && o!(M, num_threads) == 56);
    assert!(o!(M, provider) == 64 && o!(M, matcha) == 72 && o!(M, kokoro) == 128);
    assert!(o!(M, kitten) == 192 && o!(M, zipvoice) == 232 && o!(M, pocket) == 296);
    assert!(o!(M, supertonic) == 360 && o!(C, rule_fsts) == 416 && o!(C, max_num_sentences) == 424);
    assert!(o!(C, rule_fars) == 432 && o!(C, silence_scale) == 440);
}
