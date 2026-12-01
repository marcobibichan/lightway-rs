use crate::vless::{ParseStatus, VlessError, VlessParser, VlessRequest};
use futures_util::future::{select, Either};
use js_sys::{Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{closure::Closure, prelude::*, JsCast};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, AbortSignal, ReadableStream, ReadableStreamDefaultReader, StreamPipeOptions,
    WritableStream,
};
use worker::{Context, Headers, Request, Response, ResponseBody};

#[wasm_bindgen]
extern "C" {
    type IdentityTransformStream;

    #[wasm_bindgen(constructor, catch)]
    fn new() -> Result<IdentityTransformStream, JsValue>;

    #[wasm_bindgen(method, getter)]
    fn readable(this: &IdentityTransformStream) -> ReadableStream;

    #[wasm_bindgen(method, getter)]
    fn writable(this: &IdentityTransformStream) -> WritableStream;
}

const MIN_PADDING: usize = 100;
const MAX_PADDING: usize = 1000;

pub async fn handle(req: Request, ctx: Context, uuid: [u8; 16]) -> worker::Result<Response> {
    if !valid_padding(&req)? {
        return Response::error("Bad Request", 400);
    }

    let body = req
        .inner()
        .body()
        .ok_or_else(|| worker::Error::RustError("missing request body".into()))?;
    let reader: ReadableStreamDefaultReader = body.get_reader().unchecked_into();

    let read_result = read_header(&reader, uuid).await;
    reader.release_lock();

    let request = match read_result? {
        HeaderRead::Complete(request) => request,
        HeaderRead::Invalid(VlessError::UuidMismatch) => {
            return Response::error("Forbidden", 403);
        }
        HeaderRead::Invalid(_) | HeaderRead::Eof => {
            return Response::error("Invalid VLESS request", 400);
        }
    };

    let socket = match connect(&request).await {
        Ok(socket) => socket,
        Err(error) => {
            worker_sys::console_error!("outbound TCP connect failed: {error}");
            return Response::error("Bad Gateway", 502);
        }
    };
    if let Err(error) = write_initial_payload(&socket, &request.initial_payload).await {
        worker_sys::console_error!("initial TCP write failed: {error}");
        let _ = socket.close();
        return Response::error("Bad Gateway", 502);
    }

    let response_stream = IdentityTransformStream::new()?;
    let response_readable = response_stream.readable();
    let response_writable = response_stream.writable();
    let response_header = queue_vless_response_header(&response_writable)?;

    let abort = AbortController::new()?;
    let signal = abort.signal();
    let options = pipe_options(&signal);

    let upload = body.pipe_to_with_options(&socket.writable()?, &options);
    let download = socket
        .readable()?
        .pipe_to_with_options(&response_writable, &options);

    let request_signal = req.inner().signal();
    let abort_on_request = Closure::<dyn FnMut()>::new({
        let abort = abort.clone();
        move || abort.abort()
    });
    request_signal
        .add_event_listener_with_callback("abort", abort_on_request.as_ref().unchecked_ref())?;
    if request_signal.aborted() {
        abort.abort();
    }

    ctx.wait_until(manage_connection(
        upload,
        download,
        response_header,
        abort,
        socket,
        request_signal.clone(),
        abort_on_request,
    ));

    let headers = Headers::new();
    headers.set("Content-Type", "text/event-stream")?;
    headers.set("Cache-Control", "no-store")?;
    headers.set("X-Accel-Buffering", "no")?;
    headers.set("X-Padding", &response_padding())?;

    Response::from_body(ResponseBody::Stream(response_readable))
        .map(|response| response.with_headers(headers))
}

enum HeaderRead {
    Complete(VlessRequest),
    Invalid(VlessError),
    Eof,
}

async fn read_header(
    reader: &ReadableStreamDefaultReader,
    uuid: [u8; 16],
) -> worker::Result<HeaderRead> {
    let mut parser = VlessParser::new(uuid);

    loop {
        let result = JsFuture::from(reader.read()).await?;
        let done = Reflect::get(&result, &JsValue::from_str("done"))?
            .as_bool()
            .unwrap_or(false);
        let value = Reflect::get(&result, &JsValue::from_str("value"))?;

        if !value.is_undefined() && !value.is_null() {
            let chunk = value.dyn_into::<Uint8Array>()?.to_vec();
            match parser.push(&chunk) {
                Ok(ParseStatus::Complete(request)) => {
                    return Ok(HeaderRead::Complete(request));
                }
                Ok(ParseStatus::NeedMore) => {}
                Err(error) => return Ok(HeaderRead::Invalid(error)),
            }
        }

        if done {
            return Ok(HeaderRead::Eof);
        }
    }
}

async fn connect(request: &VlessRequest) -> worker::Result<worker_sys::Socket> {
    let address = Object::new();
    Reflect::set(
        &address,
        &JsValue::from_str("hostname"),
        &JsValue::from_str(&request.host),
    )?;
    Reflect::set(
        &address,
        &JsValue::from_str("port"),
        &JsValue::from_f64(f64::from(request.port)),
    )?;

    let options = Object::new();
    Reflect::set(
        &options,
        &JsValue::from_str("secureTransport"),
        &JsValue::from_str("off"),
    )?;
    Reflect::set(
        &options,
        &JsValue::from_str("allowHalfOpen"),
        &JsValue::FALSE,
    )?;

    let socket = worker_sys::connect(address.into(), options.into())?;
    JsFuture::from(socket.opened()?).await?;
    Ok(socket)
}

async fn write_initial_payload(socket: &worker_sys::Socket, payload: &[u8]) -> worker::Result<()> {
    if payload.is_empty() {
        return Ok(());
    }

    let writer = socket.writable()?.get_writer()?;
    let result = JsFuture::from(writer.write_with_chunk(&Uint8Array::from(payload))).await;
    writer.release_lock();
    result?;
    Ok(())
}

fn queue_vless_response_header(stream: &WritableStream) -> worker::Result<Promise> {
    let writer = stream.get_writer()?;
    let header = Uint8Array::from(&[0_u8, 0_u8][..]);
    let result = writer.write_with_chunk(&header);
    writer.release_lock();
    Ok(result)
}

fn pipe_options(signal: &AbortSignal) -> StreamPipeOptions {
    let options = StreamPipeOptions::new();
    options.set_signal(signal);
    options
}

async fn manage_connection(
    upload: Promise,
    download: Promise,
    response_header: Promise,
    abort: AbortController,
    socket: worker_sys::Socket,
    request_signal: AbortSignal,
    abort_on_request: Closure<dyn FnMut()>,
) {
    let upload_future = JsFuture::from(upload);
    let download_future = JsFuture::from(download);
    futures_util::pin_mut!(upload_future, download_future);

    match select(upload_future, download_future).await {
        Either::Left((Ok(_), download)) => {
            let _ = download.await;
        }
        Either::Left((Err(_), download)) => {
            abort.abort();
            let _ = download.await;
        }
        Either::Right((_, upload)) => {
            abort.abort();
            let _ = upload.await;
        }
    }

    let _ = JsFuture::from(response_header).await;
    if let Ok(closed) = socket.close() {
        let _ = JsFuture::from(closed).await;
    }
    let _ = request_signal
        .remove_event_listener_with_callback("abort", abort_on_request.as_ref().unchecked_ref());
}

fn valid_padding(req: &Request) -> worker::Result<bool> {
    let url = req.url()?;
    if url
        .query_pairs()
        .any(|(key, value)| key == "x_padding" && padding_length(&value))
    {
        return Ok(true);
    }

    if let Some(referer) = req.headers().get("Referer")? {
        if let Ok(referer) = url::Url::parse(&referer) {
            return Ok(referer
                .query_pairs()
                .any(|(key, value)| key == "x_padding" && padding_length(&value)));
        }
    }

    Ok(false)
}

fn padding_length(value: &str) -> bool {
    (MIN_PADDING..=MAX_PADDING).contains(&value.len()) && value.bytes().all(|byte| byte == b'X')
}

fn response_padding() -> String {
    let length =
        MIN_PADDING + (js_sys::Math::random() * (MAX_PADDING - MIN_PADDING + 1) as f64) as usize;
    "X".repeat(length)
}
