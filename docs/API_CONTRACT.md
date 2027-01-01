# HTTP API

The OpenAPI specification is in [openapi.yaml](openapi.yaml). JSON uses snake_case. Mutations use JSON except uploads. APIs return structured errors with a stable code and a readable message. Partial uploads/imports and bulk stream operations return successful items and per-item errors together. Metadata durations and rates use seconds and frames per second.

Browser status updates use Server-Sent Events named `status`, whose JSON data is the current full list of Stream objects. Reconnection receives a fresh snapshot. Clients may poll /api/streams as a fallback.

Frontend production assets live in frontend/dist and are embedded by the backend when built with those assets present. During frontend development, Vite proxies /api to the Axum server. The API is the data source for development and production.

Send each multipart file with field name `files`. Single and multiple upload use the same request shape. If all items fail, return a 201 batch result with an empty videos array and per-item errors. A request-level failure returns a 4xx or 5xx Error. POST /api/videos/import accepts {} for all supported files or a filenames list relative to STREAMLAB_IMPORT_DIR. Camera and display filename renames never relocate source media.
