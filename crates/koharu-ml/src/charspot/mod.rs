//! Manga OCR CharSpot v2-base: Japanese text from a crop of one text box. It
//! finds every character, classifies it, and predicts the reading order,
//! without a text decoder.
//!
//! Upstream code:
//! https://github.com/muscgab/manga-ocr-charspot/tree/e2b0f7fa6d76e6b02e5d48156fe5992fba986410
//! Checkpoint:
//! https://huggingface.co/anrihaglund/manga-ocr-charspot-v2-base/tree/e978d1b770b36f580c7639e842e375745361de9a

mod config;
mod model;
mod processor;

use anyhow::{Context, Result, ensure};
use image::DynamicImage;
use koharu_torch::{Device, Kind, Tensor};
use serde::Deserialize;

use crate::backend::TryIntoDevice;

use self::{config::Config, model::Model};

crate::model_repository!("anrihaglund/manga-ocr-charspot-v2-base" @ "e978d1b770b36f580c7639e842e375745361de9a" {
    CONFIG = "config.json",
    WEIGHTS = "model.safetensors",
    VOCABULARY = "vocab.json",
});

#[derive(Debug)]
pub struct CharSpot {
    device: Device,
    config: Config,
    model: Model,
    classes: Vec<String>,
}

#[derive(Deserialize)]
struct Vocabulary {
    characters: Vec<String>,
}

/// The kana without a standard voiced form, which alone may carry a separate
/// `゛` or `゜`, as in `あ゛`.
const MARKABLE: &str = "ぁあぃいぇえぉおなにぬねのまみむめもゃやゅゆょよらりるれろゎわをんァアィイェエォオナニヌネノマミムメモャヤュユョヨラリルレロヮン";

/// The text of each class: the vocabulary's characters, then `!?` pairs and
/// triples after the classes reserved for characters.
fn classes(characters: Vec<String>, n_cls: usize) -> Vec<String> {
    let mut classes = characters;
    classes.resize(n_cls, String::new());
    const MARKS: [char; 2] = ['!', '?'];
    for a in MARKS {
        classes.extend(MARKS.iter().map(|&b| String::from_iter([a, b])));
    }
    for a in MARKS {
        for b in MARKS {
            classes.extend(MARKS.iter().map(|&c| String::from_iter([a, b, c])));
        }
    }
    classes
}

impl CharSpot {
    pub async fn load(device: crate::Device) -> Result<Self> {
        let device: Device = device.try_into_device()?;
        let config_path = CONFIG
            .resolve()
            .await
            .context("failed to resolve CharSpot's config")?;
        let weights_path = WEIGHTS
            .resolve()
            .await
            .context("failed to resolve CharSpot's weights")?;
        let vocabulary_path = VOCABULARY
            .resolve()
            .await
            .context("failed to resolve CharSpot's vocabulary")?;
        let config: Config = serde_json::from_slice(&std::fs::read(&config_path)?)?;
        let vocabulary: Vocabulary = serde_json::from_slice(&std::fs::read(&vocabulary_path)?)?;
        let classes = classes(vocabulary.characters, config.n_cls);
        ensure!(
            classes.len() as i64 == config.rej_id && config.rej_id + 1 == config.arch.n_out,
            "CharSpot's vocabulary has {} classes but its head {} outputs",
            classes.len(),
            config.arch.n_out
        );
        let mut model = Model::new(&config.arch, device, crate::backend::precision(device))?;
        model
            .load(&weights_path)
            .context("failed to load CharSpot's weights")?;
        Ok(Self {
            device,
            config,
            model,
            classes,
        })
    }

    /// The text of each crop.
    pub fn inference(&self, images: &[DynamicImage]) -> Result<Vec<String>> {
        koharu_torch::inference_mode(|| images.iter().map(|image| self.read(image)).collect())
    }

    fn read(&self, image: &DynamicImage) -> Result<String> {
        ensure!(
            image.width() > 0 && image.height() > 0,
            "cannot recognize an empty image"
        );
        let input = processor::preprocess(&image.to_rgb8(), self.config.input.budget_cells)?;
        let pixels = Tensor::from_slice(&input.pixels)?
            .view([1, 3, i64::from(input.height), i64::from(input.width)])?
            .to(self.device)?;
        let maps = self.model.find(&pixels)?;
        let values = |tensor: &Tensor| -> Result<Vec<f32>> {
            Ok(Vec::<f32>::try_from(
                &tensor.to_kind(Kind::Float)?.to(Device::Cpu)?.view([-1])?,
            )?)
        };
        let columns = maps.heat.size()[3] as usize;
        let characters = processor::detect(
            &values(&maps.heat)?,
            &values(&maps.boxes)?,
            &values(&maps.ruby)?,
            columns,
            &self.config.decode,
        );
        if characters.boxes.is_empty() {
            return Ok(String::new());
        }
        let count = characters.boxes.len() as i64;
        let rows = |boxes: &[[f32; 4]]| -> Result<Tensor> {
            Ok(Tensor::from_slice(boxes.as_flattened())?
                .view([count, 4])?
                .to(self.device)?)
        };
        let reading = self.model.read(
            &maps,
            &rows(&characters.boxes)?,
            &rows(&characters.geometry)?,
        )?;
        let classes = values(&reading.classes)?;
        let marks = values(
            &reading
                .marks
                .to_kind(Kind::Float)?
                .softmax_int(-1, Kind::Float)?,
        )?;
        let pair = values(&reading.pair)?;
        let (start, end) = (values(&reading.start)?, values(&reading.end)?);

        let width = classes.len() / characters.boxes.len();
        let ids: Vec<usize> = classes
            .chunks_exact(width)
            .map(|row| (1..row.len()).fold(0, |best, i| if row[i] > row[best] { i } else { best }))
            .collect();
        let kept: Vec<usize> = (0..ids.len())
            .filter(|&i| ids[i] as i64 != self.config.rej_id)
            .collect();
        let pair: Vec<f32> = kept
            .iter()
            .flat_map(|&i| kept.iter().map(move |&j| (i, j)))
            .map(|(i, j)| pair[i * ids.len() + j])
            .collect();
        let pick = |values: &[f32]| -> Vec<f32> { kept.iter().map(|&i| values[i]).collect() };
        let order = processor::best_chain(
            &pair,
            &pick(&start),
            &pick(&end),
            self.config.decode.beam_width,
        );

        let mut text = String::new();
        for index in order {
            let box_index = kept[index];
            let class = &self.classes[ids[box_index]];
            text.push_str(class);
            let mark = &marks[box_index * 3 + 1..box_index * 3 + 3];
            let which = usize::from(mark[1] > mark[0]);
            let markable =
                class.chars().count() == 1 && class.chars().all(|c| MARKABLE.contains(c));
            if markable && mark[which] >= self.config.decode.mark_threshold {
                text.push_str(&self.classes[self.config.mark_ids[which]]);
            }
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::classes;

    #[test]
    fn punctuation_classes_follow_the_reserved_character_classes() {
        let classes = classes(vec!["あ".to_owned()], 3);
        assert_eq!(classes.len(), 3 + 4 + 8);
        assert_eq!(classes[0..4], ["あ", "", "", "!!"]);
        assert_eq!(classes[14], "???");
    }
}
