//! What a place has around it when no hour of the day decides about that: the light of the sky and haze over far things.

use std::sync::Arc;

use anyhow::Result;
use glam::Vec3;
use heaven_gpu::Gpu;
use heaven_render::{Fog, Frame, Rain, Renderer};
use serde_json::Value;

use crate::{Library, location::floats, owned::Uses, place::number};

#[derive(Clone, Default)]
pub struct Weather {
    pub sky: Vec3,
    pub dome: Option<Arc<str>>,
    pub fog: Option<Fog>,
    pub rain: Option<Rain>,
}

impl Weather {
    /// `picture` is the part of montage.json under `engine`: `sky` is a colour, `dome` a texture around everything, and `fog` has a
    /// `color`, how much a metre takes away (`extinction`), and the most that it hides (`opacity`) from so many metres on (`start`).
    pub fn of(picture: &Value) -> Self {
        let color = |from: &Value| Some(floats(from)).filter(|it| it.len() == 3).map(|it| Vec3::from_slice(&it));
        let fog = picture.get("fog").map(|it| Fog {
            color: color(&it["color"]).unwrap_or(Vec3::ONE),
            thick: number(it, "extinction").unwrap_or(0.002),
            fall: number(it, "fall").unwrap_or(0.0),
            height: number(it, "height").unwrap_or(0.0),
            start: number(it, "start").unwrap_or(0.0),
            most: number(it, "opacity").unwrap_or(1.0),
            dome_horizon: None,
        });
        Self { sky: color(&picture["sky"]).unwrap_or(Vec3::ZERO), dome: picture["dome"].as_str().map(Into::into), fog, rain: None }
    }

    pub fn load(&self, gpu: &mut Gpu, renderer: &mut Renderer, library: &mut Library) -> Result<Option<Uses>> {
        self.dome.as_ref().map(|dome| library.texture(gpu, renderer, dome)).transpose()
    }

    pub fn fill(&self, lit: bool, frame: &mut Frame) {
        frame.sky = if lit { self.sky } else { Vec3::ZERO };
        frame.dome = self.dome.clone();
        frame.fog = self.fog;
        frame.rain = self.rain;
        frame.outside = None;
    }
}
