//! BlurNSFW's blurred pictures (P.15).
//!
//! The proxy's copy of BlurNSFW points the previews of pictures in age-restricted channels at
//! `GET /__phoecord/blur?src=<link>&r=<radius>` on this listener
//! (`phoecord_plugins::blur_nsfw::blur_url`). Here the picture is fetched from Discord (only
//! `https` on Discord's media hosts, `blur_nsfw::blurrable`), decoded, blurred and served.
//! Nothing sharp is ever sent back: a picture that cannot be fetched or decoded is answered
//! with an error, and the client shows a broken picture instead.

use crate::Proxy;
use crate::rest::{Body, empty, full};
use anyhow::{Context, Result, bail};
use http_body_util::{BodyExt, Limited};
use hyper::header::{self, HeaderValue};
use hyper::{Request, Response, StatusCode};
use image::{DynamicImage, GenericImageView, ImageFormat, imageops};
use phoecord_plugins::blur_nsfw::{BLUR_AMOUNT, BLUR_PATH, MAX_BLUR, blurrable};
use std::io::Cursor;
use std::sync::Arc;

/// The biggest picture fetched, and the longest side it is blurred at (larger ones are scaled
/// down first: the blur hides the detail anyway).
const MAX_BYTES: usize = 25 * 1024 * 1024;
const MAX_SIDE: u32 = 1024;

/// Whether `path` is the blur route.
pub fn is_blur_path(path: &str) -> bool {
    path == BLUR_PATH
}

/// `src` and the radius from the query; `None` for a link the proxy may not fetch.
pub fn parse_query(query: &str) -> Option<(String, u32)> {
    let mut src = None;
    let mut radius = BLUR_AMOUNT;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "src" => src = Some(percent_decode(v)?),
            "r" => radius = v.parse().ok()?,
            _ => {}
        }
    }
    let src = src.filter(|s| blurrable(s))?;
    Some((src, radius.clamp(1, MAX_BLUR) as u32))
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Blurs `img` by `radius` (in the picture's own pixels) and encodes it: PNG when it has
/// transparency, else JPEG. Returns the bytes and their content type.
pub fn blur_image(img: DynamicImage, radius: u32) -> Result<(Vec<u8>, &'static str)> {
    let (w, h) = img.dimensions();
    let scale = (MAX_SIDE as f32 / w.max(h).max(1) as f32).min(1.0);
    let img = if scale < 1.0 {
        img.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        img
    };
    let sigma = (radius as f32 * scale).max(1.0);
    let alpha = img.color().has_alpha();
    let mut out = Cursor::new(Vec::new());
    if alpha {
        DynamicImage::ImageRgba8(imageops::fast_blur(&img.to_rgba8(), sigma))
            .write_to(&mut out, ImageFormat::Png)?;
        Ok((out.into_inner(), "image/png"))
    } else {
        DynamicImage::ImageRgb8(imageops::fast_blur(&img.to_rgb8(), sigma))
            .write_to(&mut out, ImageFormat::Jpeg)?;
        Ok((out.into_inner(), "image/jpeg"))
    }
}

async fn fetch(app: &Proxy, src: &str) -> Result<Vec<u8>> {
    let rest = src.strip_prefix("https://").context("not https")?;
    let (host, path) = match rest.find(['/', '?']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let path = if path.starts_with('?') {
        format!("/{path}")
    } else {
        path.to_string()
    };
    let up = app.host_pool(host)?;
    let req = Request::get(path)
        .header(header::HOST, host)
        .header(header::ACCEPT, "image/png,image/jpeg,image/gif,image/webp")
        .body(empty())?;
    let (res, _) = up.send(req).await?;
    if !res.status().is_success() {
        bail!("{host} answered {}", res.status());
    }
    let body = Limited::new(res.into_body(), MAX_BYTES)
        .collect()
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(body.to_bytes().to_vec())
}

async fn serve(app: &Proxy, query: &str) -> Result<Response<Body>> {
    let (src, radius) = parse_query(query).context("not a picture the proxy blurs")?;
    let bytes = fetch(app, &src).await?;
    let (png, kind) =
        tokio::task::spawn_blocking(move || blur_image(image::load_from_memory(&bytes)?, radius))
            .await??;
    let mut r = Response::new(full(png));
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    Ok(r)
}

/// Answers a request for the blur route.
pub async fn handle(app: Arc<Proxy>, query: &str) -> Response<Body> {
    match serve(&app, query).await {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!("blur: {e:#}");
            let mut r = Response::new(empty());
            *r.status_mut() = StatusCode::BAD_GATEWAY;
            r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    #[test]
    fn the_query_names_a_discord_picture_and_a_bounded_radius() {
        let (src, r) =
            parse_query("src=https%3A%2F%2Fcdn.discordapp.com%2Fa.png%3Fx%3D1&r=99").unwrap();
        assert_eq!(src, "https://cdn.discordapp.com/a.png?x=1");
        assert_eq!(r, MAX_BLUR as u32);
        assert_eq!(
            parse_query("src=https%3A%2F%2Fmedia.discordapp.net%2Fa.png")
                .unwrap()
                .1,
            BLUR_AMOUNT as u32
        );
        assert!(parse_query("src=https%3A%2F%2Fexample.com%2Fa.png").is_none());
        assert!(parse_query("src=http%3A%2F%2Fcdn.discordapp.com%2Fa.png").is_none());
        assert!(parse_query("r=5").is_none());
        assert!(parse_query("src=%zz").is_none());
        assert!(parse_query("src=https%3A%2F%2Fcdn.discordapp.com%2Fa.png&r=x").is_none());
    }

    #[test]
    fn the_link_the_plugin_makes_parses_back() {
        let enc = "https://media.discordapp.net/attachments/1/2/a.png?ex=1&is=2";
        let url = phoecord_plugins::blur_nsfw::blur_url("http://127.0.0.1:1", enc, 7);
        let query = url.split_once('?').unwrap().1;
        assert_eq!(parse_query(query), Some((enc.to_string(), 7)));
    }

    #[test]
    fn a_sharp_edge_is_smeared_and_big_pictures_are_scaled_down() {
        let img = ImageBuffer::from_fn(64, 64, |x, _| {
            if x < 32 {
                Rgb([0u8, 0, 0])
            } else {
                Rgb([255, 255, 255])
            }
        });
        let (bytes, kind) = blur_image(DynamicImage::ImageRgb8(img), 8).unwrap();
        assert_eq!(kind, "image/jpeg");
        let out = image::load_from_memory(&bytes).unwrap().to_rgb8();
        let edge = out.get_pixel(31, 32)[0];
        assert!(edge > 40 && edge < 215, "edge {edge} is not blurred");

        let big = ImageBuffer::from_pixel(3000, 1500, Rgba([10u8, 20, 30, 128]));
        let (bytes, kind) = blur_image(DynamicImage::ImageRgba8(big), 10).unwrap();
        assert_eq!(kind, "image/png");
        let out = image::load_from_memory(&bytes).unwrap();
        assert_eq!(out.dimensions(), (1024, 512));
    }
}
