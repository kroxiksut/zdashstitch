// SPDX-License-Identifier: MIT OR Apache-2.0

use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use zdashstitch_application::dashboard_files::{self, FileEdit};

use super::super::{parse, request_invalid};
use super::{
    BrowserTransferService, CatalogLibrary, DraftsHandle, Failure, LocalSecurity, blocking,
    transfer_error,
};

pub(super) fn routes() -> Router<LocalSecurity> {
    Router::new()
        .route("/library/dashboard-files/{id}/inspect", post(inspect))
        .route("/library/dashboard-files/{id}/copy", post(copy))
}

fn invalid() -> Failure {
    Failure::Code(StatusCode::UNPROCESSABLE_ENTITY, "dashboard_file_invalid")
}

async fn inspect(
    Extension(transfers): Extension<BrowserTransferService>,
    Path(id): Path<String>,
) -> Response {
    let files = match transfers.take_upload_set(&id) {
        Ok(files) => files,
        Err(error) => return transfer_error(error),
    };
    let result = blocking(move || {
        let [file] = files.as_slice() else {
            return Err(request_invalid());
        };
        let view =
            dashboard_files::preview(&file.relative_path, &file.bytes).ok_or_else(invalid)?;
        if serde_json::to_vec(&view).map_err(|_| invalid())?.len()
            > crate::security::JSON_BODY_LIMIT
        {
            return Err(invalid());
        }
        Ok(view)
    })
    .await;
    super::respond(StatusCode::OK, result)
}

async fn copy(
    Extension(handle): Extension<DraftsHandle>,
    Extension(transfers): Extension<BrowserTransferService>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let files = match transfers.take_upload_set(&id) {
        Ok(files) => files,
        Err(error) => return transfer_error(error),
    };
    let result = blocking(move || {
        let [file] = files.as_slice() else {
            return Err(request_invalid());
        };
        let edit: FileEdit = parse(&body)?;
        let library = CatalogLibrary::new(handle.root()?);
        dashboard_files::save_copy(&file.relative_path, &file.bytes, edit, &library)
            .ok_or_else(invalid)
    })
    .await;
    match result {
        Err(error) => error.into_response(),
        Ok(output) => match transfers.register_download(output.name, output.bytes) {
            Ok(download) => (StatusCode::CREATED, Json(download)).into_response(),
            Err(error) => transfer_error(error),
        },
    }
}
