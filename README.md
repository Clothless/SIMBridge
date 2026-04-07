# SIMBridge

A multi-SIM management server written in Rust using Tokio, Axum, and SQLx. It provides a secure JSON HTTP API for interacting with SMS, voice calls, and telemetry of physical SIM cards mounted via USB serial interfaces.

# SIMBridge

A multi-SIM management server written in Rust using Tokio, Axum, and SQLx. It provides a secure JSON HTTP API for interacting with SMS, voice calls, and telemetry of physical SIM cards mounted via USB serial interfaces.

## 🚀 Recommended Run Mode (Windows/Hardware)

For the server to access your physical SIM card modems (e.g., **COM3**), it is recommended to run the application **natively** on your host while keeping the database in **Docker**.

### 1. Start the Database (Docker)
Ensure your database is running in the background:
```powershell
docker-compose up -d postgres
```

### 2. Start the SIMBridge Server (Native)
Run the application natively to allow direct serial port access:
```powershell
cargo run --release
```
The server will start listening on `http://localhost:8090`.

### 3. Verify Hardware Detection
Once started, you can check if your modems are detected:
- **Health Check**: [http://localhost:8090/health](http://localhost:8090/health)
- **SIM List**: [http://localhost:8090/sims](http://localhost:8090/sims)

---

## 🛠️ Operational Guide

### Lifecycle Management
- **Start All**: `docker-compose up -d postgres` THEN `cargo run --release`.
- **Stop App**: Press `Ctrl+C` in the terminal where `cargo` is running.
- **Stop Database**: `docker-compose stop postgres` (to keep data) or `docker-compose down` (to remove containers).
- **Restart Database**: `docker-compose restart postgres`.
- **Status (DB)**: `docker-compose ps`.

### Hardware Detection
The **Modem Manager** background task automatically polls for hardware every 5 seconds.
- **Windows**: Automatically detects all `COM*` ports.
- **Linux**: Scans `/dev/ttyUSB*` and all available serial devices.
- **Auto-Sync**: Newly discovered SIM cards are automatically saved to the database upon initialization.

### Configuration (`config.toml`)
- `[server] bind`: Change the listening address (default `0.0.0.0:8090`).
- `[database] url`: Points to your Postgres instance (default `localhost:5433`).
- `[modems] poll_interval_secs`: How often to scan for new hardware.

---

## 💻 Running purely in Docker (No Hardware)
If you are testing the API without physical hardware, you can run everything in Docker:
```bash
docker-compose up -d
```
*Note: On Windows, the Dockerized app will NOT see your physical COM ports.*

---

## 🔒 Security & Documentation
- **API Docs**: Visit `http://localhost:8090/docs` for Swagger UI.
- **Authentication**: Most endpoints require a **Bearer Token**.
- **Admin Access**: Restricted endpoints (`/tokens`, `/traces`) require a token with `is_admin = true`.
- **Generate Tokens**: Use the `/tokens` (POST) endpoint to create secure keys.
