//! Capture du micro (cpal) -> mono 16 kHz i16, envoyee par blocs dans un canal.
use crate::resample::Reechantillonneur;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream};
use std::sync::mpsc::SyncSender;

pub fn liste_micros() -> Vec<String> {
    let hote = cpal::default_host();
    match hote.input_devices() {
        Ok(it) => it.filter_map(|d| d.name().ok()).collect(),
        Err(e) => {
            log::warn!("liste des micros illisible : {e}");
            Vec::new()
        }
    }
}

fn choisir(nom: &Option<String>) -> Result<cpal::Device, String> {
    let hote = cpal::default_host();
    if let Some(n) = nom.as_ref().filter(|n| !n.trim().is_empty()) {
        let n = n.to_lowercase();
        if let Ok(it) = hote.input_devices() {
            for d in it {
                if d.name().map(|x| x.to_lowercase().contains(&n)).unwrap_or(false) {
                    return Ok(d);
                }
            }
        }
        log::warn!("micro « {} » introuvable, micro par defaut", n);
    }
    hote.default_input_device().ok_or_else(|| "aucun micro disponible".to_string())
}

fn construire<T: SizedSample>(dev: &cpal::Device, cfg: &cpal::StreamConfig, tx: SyncSender<Vec<i16>>) -> Result<Stream, String>
where
    f32: FromSample<T>,
{
    let canaux = cfg.channels.max(1) as usize;
    let mut reech = Reechantillonneur::nouveau(cfg.sample_rate.0, 16000);
    let mut mono: Vec<f32> = Vec::new();
    dev.build_input_stream(
        cfg,
        move |donnees: &[T], _| {
            mono.clear();
            for trame in donnees.chunks(canaux) {
                let mut s = 0.0f32;
                for &x in trame {
                    s += f32::from_sample(x);
                }
                mono.push(s / canaux as f32);
            }
            let mut sortie = Vec::with_capacity(mono.len() * 16000 / 44100 + 8);
            reech.traiter(&mono, &mut sortie);
            if !sortie.is_empty() && tx.try_send(sortie).is_err() {
                log::debug!("micro : blocs perdus (canal plein)");
            }
        },
        |e| log::warn!("flux micro : {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

/// Ouvre le flux micro. Il est vraiment ferme quand le `Stream` retourne est detruit.
pub fn ouvrir(nom: &Option<String>, tx: SyncSender<Vec<i16>>) -> Result<Stream, String> {
    let dev = choisir(nom)?;
    // on prefere un format qui accepte 16 kHz directement (pas de reechantillonnage)
    let mut choix: Option<cpal::SupportedStreamConfig> = None;
    if let Ok(it) = dev.supported_input_configs() {
        let mut v: Vec<_> = it.filter(|c| c.min_sample_rate().0 <= 16000 && c.max_sample_rate().0 >= 16000).collect();
        v.sort_by_key(|c| c.channels());
        if let Some(c) = v.into_iter().next() {
            choix = Some(c.with_sample_rate(cpal::SampleRate(16000)));
        }
    }
    let choix = match choix {
        Some(c) => c,
        None => dev.default_input_config().map_err(|e| e.to_string())?,
    };
    log::info!("micro : {} ({} Hz, {} canaux, {:?})", dev.name().unwrap_or_default(), choix.sample_rate().0, choix.channels(), choix.sample_format());
    let format = choix.sample_format();
    let cfg: cpal::StreamConfig = choix.into();
    let flux = match format {
        SampleFormat::F32 => construire::<f32>(&dev, &cfg, tx)?,
        SampleFormat::I16 => construire::<i16>(&dev, &cfg, tx)?,
        SampleFormat::U16 => construire::<u16>(&dev, &cfg, tx)?,
        SampleFormat::I32 => construire::<i32>(&dev, &cfg, tx)?,
        autre => return Err(format!("format audio non gere : {autre:?}")),
    };
    flux.play().map_err(|e| e.to_string())?;
    Ok(flux)
}
