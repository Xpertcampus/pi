//! JS bindings for `packages/tui/src/terminal-image.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use napi_derive::napi;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

#[allow(dead_code)]
fn run<T>(f: impl FnOnce() -> Result<T, String>) -> napi::Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result.map_err(napi::Error::from_reason),
        Err(payload) => Err(napi::Error::from_reason(format!(
            "Rust panic: {}",
            panic_message(&*payload)
        ))),
    }
}

/// `isImageLine`.
#[napi(js_name = "isImageLine")]
pub fn is_image_line(line: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_image_line(line)?;
        Ok(out)
    })
}

/// `stripImageSequences`.
#[napi(js_name = "stripImageSequences")]
pub fn strip_image_sequences(line: String) -> napi::Result<String> {
    run(move || {
        let out = port::strip_image_sequences(line)?;
        Ok(out)
    })
}

/// `encodeKitty`.
#[napi(js_name = "encodeKitty")]
pub fn encode_kitty(base64_data: String, options: String) -> napi::Result<String> {
    run(move || {
        let options = crate::js::from_json(&options)?;
        let out = port::encode_kitty(base64_data, options)?;
        crate::js::to_json(&out)
    })
}

/// `deleteKittyImage`.
#[napi(js_name = "deleteKittyImage")]
pub fn delete_kitty_image(image_id: f64) -> napi::Result<String> {
    run(move || {
        let out = port::delete_kitty_image(image_id)?;
        Ok(out)
    })
}

/// `deleteAllKittyImages`.
#[napi(js_name = "deleteAllKittyImages")]
pub fn delete_all_kitty_images() -> napi::Result<String> {
    run(move || {
        let out = port::delete_all_kitty_images()?;
        Ok(out)
    })
}

/// `deleteAllKittyPlacements`.
#[napi(js_name = "deleteAllKittyPlacements")]
pub fn delete_all_kitty_placements() -> napi::Result<String> {
    run(move || {
        let out = port::delete_all_kitty_placements()?;
        Ok(out)
    })
}

/// `encodeITerm2`.
#[napi(js_name = "encodeITerm2")]
pub fn encode_i_term2(base64_data: String, options: String) -> napi::Result<String> {
    run(move || {
        let options = crate::js::from_json(&options)?;
        let out = port::encode_i_term2(base64_data, options)?;
        Ok(out)
    })
}

/// `calculateImageCellSize`.
#[napi(js_name = "calculateImageCellSize")]
pub fn calculate_image_cell_size(
    image_dimensions: String,
    max_width_cells: f64,
    max_height_cells: String,
    cell_dimensions: String,
    optimize_aspect_ratio: Option<bool>,
) -> napi::Result<String> {
    run(move || {
        let image_dimensions = crate::js::from_json(&image_dimensions)?;
        let max_height_cells = crate::js::from_json(&max_height_cells)?;
        let cell_dimensions = crate::js::from_json(&cell_dimensions)?;
        let out = port::calculate_image_cell_size(
            image_dimensions,
            max_width_cells,
            max_height_cells,
            cell_dimensions,
            optimize_aspect_ratio,
        )?;
        crate::js::to_json(&out)
    })
}

/// `calculateImageRows`.
#[napi(js_name = "calculateImageRows")]
pub fn calculate_image_rows(
    image_dimensions: String,
    target_width_cells: f64,
    cell_dimensions: String,
) -> napi::Result<f64> {
    run(move || {
        let image_dimensions = crate::js::from_json(&image_dimensions)?;
        let cell_dimensions = crate::js::from_json(&cell_dimensions)?;
        let out =
            port::calculate_image_rows(image_dimensions, target_width_cells, cell_dimensions)?;
        Ok(out)
    })
}

/// `getPngDimensions`.
#[napi(js_name = "getPngDimensions")]
pub fn get_png_dimensions(base64_data: String) -> napi::Result<String> {
    run(move || {
        let out = port::get_png_dimensions(base64_data)?;
        crate::js::to_json(&out)
    })
}

/// `getJpegDimensions`.
#[napi(js_name = "getJpegDimensions")]
pub fn get_jpeg_dimensions(base64_data: String) -> napi::Result<String> {
    run(move || {
        let out = port::get_jpeg_dimensions(base64_data)?;
        crate::js::to_json(&out)
    })
}

/// `getGifDimensions`.
#[napi(js_name = "getGifDimensions")]
pub fn get_gif_dimensions(base64_data: String) -> napi::Result<String> {
    run(move || {
        let out = port::get_gif_dimensions(base64_data)?;
        crate::js::to_json(&out)
    })
}

/// `getWebpDimensions`.
#[napi(js_name = "getWebpDimensions")]
pub fn get_webp_dimensions(base64_data: String) -> napi::Result<String> {
    run(move || {
        let out = port::get_webp_dimensions(base64_data)?;
        crate::js::to_json(&out)
    })
}

/// `getImageDimensions`.
#[napi(js_name = "getImageDimensions")]
pub fn get_image_dimensions(base64_data: String, mime_type: String) -> napi::Result<String> {
    run(move || {
        let out = port::get_image_dimensions(base64_data, mime_type)?;
        crate::js::to_json(&out)
    })
}

/// `hyperlink`.
#[napi(js_name = "hyperlink")]
pub fn hyperlink(text: String, url: String) -> napi::Result<String> {
    run(move || {
        let out = port::hyperlink(text, url)?;
        Ok(out)
    })
}

// ---- the binary wire ------------------------------------------------------------------------

type WireBuffers = (
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint32Array,
);

thread_local! {
    static WIRE: std::cell::RefCell<Option<WireBuffers>> = const { std::cell::RefCell::new(None) };
    static PENDING: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Registers the argument, result and argument-length buffers `index.cjs` uses.
#[napi(js_name = "rustAnythingWireInit")]
pub fn rust_anything_wire_init(
    input: napi::bindgen_prelude::Uint8Array,
    output: napi::bindgen_prelude::Uint8Array,
    len: napi::bindgen_prelude::Uint32Array,
) {
    WIRE.with(|w| *w.borrow_mut() = Some((input, output, len)));
}

/// Copies a result that did not fit into the (now larger) result buffer.
#[napi(js_name = "rustAnythingWireFlush")]
pub fn rust_anything_wire_flush() -> f64 {
    let bytes = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    WIRE.with(|w| {
        let mut w = w.borrow_mut();
        let Some((_, output, _)) = w.as_mut() else {
            return -1.0;
        };
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        n as f64
    })
}

/// Reads the argument bytes (`wLen[0]` of them), runs `f`, and writes its result; a negative
/// return is the size of a result that did not fit, kept for `rustAnythingWireFlush`.
fn wire_io(
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> napi::Result<f64> {
    WIRE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some((input, output, len)) = guard.as_mut() else {
            return Err(napi::Error::from_reason(
                "rust-anything: the wire buffers are not registered",
            ));
        };
        let len = (len.first().copied().unwrap_or(0) as usize).min(input.len());
        let mut w = wire::Writer(SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut())));
        w.0.clear();
        let result = run(|| f(&mut wire::Reader::new(&input[..len]), &mut w));
        let keep = |w: wire::Writer| SCRATCH.with(|s| *s.borrow_mut() = w.0);
        match result {
            // A result of another shape than the TS type: JS runs the call through JSON.
            Err(e) if e.reason.starts_with(wire::MISMATCH) => {
                keep(w);
                return Ok(f64::NAN);
            }
            Err(e) => {
                keep(w);
                let mut m = wire::Writer::default();
                m.string16(&e.reason);
                // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
                let out = unsafe { output.as_mut() };
                if m.0.len() > out.len() {
                    return Err(e);
                }
                out[..m.0.len()].copy_from_slice(&m.0);
                return Ok(f64::INFINITY);
            }
            Ok(()) => {}
        }
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = w.0.len();
        if n > out.len() {
            PENDING.with(|p| *p.borrow_mut() = w.0);
            return Ok(-(n as f64));
        }
        out[..n].copy_from_slice(&w.0);
        keep(w);
        Ok(n as f64)
    })
}

/// `isImageLine` over the binary wire.
#[napi(js_name = "isImageLineWire")]
pub fn is_image_line_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let line: String = r.string16()?;
        let out = &port::is_image_line(line)?;
        w.bool(*out);
        Ok(())
    })
}

/// `stripImageSequences` over the binary wire.
#[napi(js_name = "stripImageSequencesWire")]
pub fn strip_image_sequences_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let line: String = r.string16()?;
        let out = &port::strip_image_sequences(line)?;
        w.string16(out);
        Ok(())
    })
}

static S_ENCODE_KITTY_1: wire::Schema = wire::Schema::Dyn;
static S_ENCODE_KITTY_OUT: wire::Schema = wire::Schema::Str16;

/// `encodeKitty` over the binary wire.
#[napi(js_name = "encodeKittyWire")]
pub fn encode_kitty_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let base64_data: String = r.string16()?;
        let options: Value = wire::read_value(r, &S_ENCODE_KITTY_1)?;
        let out = &port::encode_kitty(base64_data, options)?;
        wire::write_value(w, out, &S_ENCODE_KITTY_OUT)?;
        Ok(())
    })
}

/// `deleteKittyImage` over the binary wire.
#[napi(js_name = "deleteKittyImageWire")]
pub fn delete_kitty_image_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let image_id: f64 = r.f64()?;
        let out = &port::delete_kitty_image(image_id)?;
        w.string16(out);
        Ok(())
    })
}

/// `deleteAllKittyImages` over the binary wire.
#[napi(js_name = "deleteAllKittyImagesWire")]
pub fn delete_all_kitty_images_wire() -> napi::Result<f64> {
    wire_io(|_r, w| {
        let out = &port::delete_all_kitty_images()?;
        w.string16(out);
        Ok(())
    })
}

/// `deleteAllKittyPlacements` over the binary wire.
#[napi(js_name = "deleteAllKittyPlacementsWire")]
pub fn delete_all_kitty_placements_wire() -> napi::Result<f64> {
    wire_io(|_r, w| {
        let out = &port::delete_all_kitty_placements()?;
        w.string16(out);
        Ok(())
    })
}

static S_ENCODE_I_TERM2_1: wire::Schema = wire::Schema::Dyn;

/// `encodeITerm2` over the binary wire.
#[napi(js_name = "encodeITerm2Wire")]
pub fn encode_i_term2_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let base64_data: String = r.string16()?;
        let options: Value = wire::read_value(r, &S_ENCODE_I_TERM2_1)?;
        let out = &port::encode_i_term2(base64_data, options)?;
        w.string16(out);
        Ok(())
    })
}

static S_CALCULATE_IMAGE_CELL_SIZE_0: wire::Schema = wire::Schema::Dyn;
static S_CALCULATE_IMAGE_CELL_SIZE_2: wire::Schema = wire::Schema::Dyn;
static S_CALCULATE_IMAGE_CELL_SIZE_3: wire::Schema = wire::Schema::Dyn;
static S_CALCULATE_IMAGE_CELL_SIZE_OUT: wire::Schema =
    wire::Schema::Obj(&[("columns", wire::Schema::Num), ("rows", wire::Schema::Num)]);

/// `calculateImageCellSize` over the binary wire.
#[napi(js_name = "calculateImageCellSizeWire")]
pub fn calculate_image_cell_size_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let image_dimensions: Value = wire::read_value(r, &S_CALCULATE_IMAGE_CELL_SIZE_0)?;
        let max_width_cells: f64 = r.f64()?;
        let max_height_cells: Value = wire::read_value(r, &S_CALCULATE_IMAGE_CELL_SIZE_2)?;
        let cell_dimensions: Value = wire::read_value(r, &S_CALCULATE_IMAGE_CELL_SIZE_3)?;
        let optimize_aspect_ratio: Option<bool> = r.opt_js(|r| r.bool())?;
        let out = &port::calculate_image_cell_size(
            image_dimensions,
            max_width_cells,
            max_height_cells,
            cell_dimensions,
            optimize_aspect_ratio,
        )?;
        wire::write_value(w, out, &S_CALCULATE_IMAGE_CELL_SIZE_OUT)?;
        Ok(())
    })
}

static S_CALCULATE_IMAGE_ROWS_0: wire::Schema = wire::Schema::Dyn;
static S_CALCULATE_IMAGE_ROWS_2: wire::Schema = wire::Schema::Dyn;

/// `calculateImageRows` over the binary wire.
#[napi(js_name = "calculateImageRowsWire")]
pub fn calculate_image_rows_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let image_dimensions: Value = wire::read_value(r, &S_CALCULATE_IMAGE_ROWS_0)?;
        let target_width_cells: f64 = r.f64()?;
        let cell_dimensions: Value = wire::read_value(r, &S_CALCULATE_IMAGE_ROWS_2)?;
        let out =
            &port::calculate_image_rows(image_dimensions, target_width_cells, cell_dimensions)?;
        w.f64(*out);
        Ok(())
    })
}

static S_GET_PNG_DIMENSIONS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("widthPx", wire::Schema::Num),
    ("heightPx", wire::Schema::Num),
]));

/// `getPngDimensions` over the binary wire.
#[napi(js_name = "getPngDimensionsWire")]
pub fn get_png_dimensions_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let base64_data: String = r.string16()?;
        let out = &port::get_png_dimensions(base64_data)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_GET_PNG_DIMENSIONS_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_GET_JPEG_DIMENSIONS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("widthPx", wire::Schema::Num),
    ("heightPx", wire::Schema::Num),
]));

/// `getJpegDimensions` over the binary wire.
#[napi(js_name = "getJpegDimensionsWire")]
pub fn get_jpeg_dimensions_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let base64_data: String = r.string16()?;
        let out = &port::get_jpeg_dimensions(base64_data)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_GET_JPEG_DIMENSIONS_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_GET_GIF_DIMENSIONS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("widthPx", wire::Schema::Num),
    ("heightPx", wire::Schema::Num),
]));

/// `getGifDimensions` over the binary wire.
#[napi(js_name = "getGifDimensionsWire")]
pub fn get_gif_dimensions_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let base64_data: String = r.string16()?;
        let out = &port::get_gif_dimensions(base64_data)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_GET_GIF_DIMENSIONS_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_GET_WEBP_DIMENSIONS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("widthPx", wire::Schema::Num),
    ("heightPx", wire::Schema::Num),
]));

/// `getWebpDimensions` over the binary wire.
#[napi(js_name = "getWebpDimensionsWire")]
pub fn get_webp_dimensions_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let base64_data: String = r.string16()?;
        let out = &port::get_webp_dimensions(base64_data)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_GET_WEBP_DIMENSIONS_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_GET_IMAGE_DIMENSIONS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("widthPx", wire::Schema::Num),
    ("heightPx", wire::Schema::Num),
]));

/// `getImageDimensions` over the binary wire.
#[napi(js_name = "getImageDimensionsWire")]
pub fn get_image_dimensions_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let base64_data: String = r.string16()?;
        let mime_type: String = r.string16()?;
        let out = &port::get_image_dimensions(base64_data, mime_type)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_GET_IMAGE_DIMENSIONS_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `hyperlink` over the binary wire.
#[napi(js_name = "hyperlinkWire")]
pub fn hyperlink_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let url: String = r.string16()?;
        let out = &port::hyperlink(text, url)?;
        w.string16(out);
        Ok(())
    })
}
