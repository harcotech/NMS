PLAN.md
NMS - Network Monitoring System
Web-Based Switch Monitoring Using SNMP

Project Name: Network Monitoring System (NMS)
Project Type: Web-Based Network Monitoring
Backend: Rust + Axum + Tokio
Frontend: React.js + TypeScript + Vite
Database: PostgreSQL
Database Driver: SQLx
Monitoring Protocol: SNMP v2c / SNMP v3
Real-time Communication: WebSocket
Deployment: Docker + Docker Compose + Nginx
Document Version: 2.0
Status: Planning

1. PROJECT OVERVIEW
1.1 Description

Network Monitoring System (NMS) merupakan aplikasi berbasis web untuk melakukan monitoring perangkat jaringan, khususnya managed switch, menggunakan protokol SNMP (Simple Network Management Protocol).

Aplikasi dikembangkan menggunakan Rust sebagai backend dan React.js sebagai frontend.

Sistem memungkinkan administrator melakukan monitoring berbagai perangkat switch dari satu dashboard terpusat.

Informasi yang dimonitor meliputi:

Device availability (UP/DOWN).
Interface status.
Interface bandwidth RX/TX.
CPU utilization.
Memory utilization.
Device uptime.
Interface errors dan packet drops.
Historical traffic.
Network alerts.
Device information.
Network topology.
LLDP/CDP neighbor information.
1.2 Project Objectives
Membangun sistem monitoring jaringan berbasis web.
Mendukung monitoring switch multi-vendor.
Mengimplementasikan SNMP v2c dan SNMP v3.
Mengumpulkan data monitoring secara asynchronous.
Menampilkan traffic bandwidth secara near real-time.
Menyimpan historical monitoring data.
Memberikan notifikasi ketika terjadi gangguan.
Menyediakan dashboard yang informatif dan responsif.
Menyediakan REST API untuk integrasi dengan sistem lain.
Menyediakan network topology dan device discovery.
2. TECHNOLOGY STACK
2.1 Backend - Rust
Technology	Purpose
Rust Stable	Main programming language
Axum	HTTP API framework
Tokio	Async runtime
Tower	Middleware
Tower HTTP	CORS, tracing, HTTP middleware
Serde	Serialization/deserialization
SQLx	Async PostgreSQL database
snmp2	SNMP client library candidate
Tracing	Application logging
Validator	Request validation
JSON Web Token	Authentication
Argon2	Password hashing
Rustls	TLS support
Reqwest	External HTTP integrations
Chrono	Date and time management
UUID	Unique identifiers

SNMP library harus dievaluasi terlebih dahulu berdasarkan dukungan SNMP v2c, SNMP v3, GET, GETBULK, WALK, timeout, dan kompatibilitas Tokio.

2.2 Frontend - React.js
Technology	Purpose
React.js	Frontend framework
TypeScript	Type safety
Vite	Build tool
Tailwind CSS	Styling
shadcn/ui	UI components
TanStack Query	API state management
React Router	Routing
Axios	HTTP client
Recharts	Traffic visualization
Lucide React	Icons
Zustand	Client-side state management
date-fns	Date formatting
2.3 Database & Infrastructure
Technology	Purpose
PostgreSQL	Primary database
Redis	Optional caching and queue
Docker	Containerization
Docker Compose	Service orchestration
Nginx	Reverse proxy
Linux Ubuntu	Deployment server
3. SYSTEM ARCHITECTURE
3.1 High-Level Architecture
text
                  NETWORK ADMINISTRATOR
                           |
                    +------v------+
                    | Web Browser |
                    +------+------+
                           |
                    +------v------+
                    |  React.js   |
                    | TypeScript  |
                    +------+------+
                           |
                    REST API / WebSocket
                           |
                    +------v------+
                    |    Nginx    |
                    +------+------+
                           |
                    +------v------+
                    |  Rust API   |
                    |    Axum     |
                    +------+------+
                           |
             +-------------+-------------+
             |             |             |
       +-----v------+ +----v-------+ +---v--------+
       | Device     | | Monitoring | | Alert      |
       | Management | | API        | | Management |
       +------------+ +------------+ +------------+
                           |
                    +------v------+
                    | PostgreSQL  |
                    +-------------+

==================================================

              INDEPENDENT MONITORING WORKER

                    +-------------+
                    | Rust Worker |
                    | Tokio Runtime|
                    +------+------+
                           |
                    +------v------+
                    | Scheduler   |
                    +------+------+
                           |
                    +------v------+
                    | SNMP Engine |
                    +------+------+
                           |
                    SNMP GET / GETBULK / WALK
                           |
              +------------+------------+
              |            |            |
           +--v---+     +--v---+     +--v---+
           | SW-01|     | SW-02|     | SW-03|
           +------+     +------+     +------+
                           |
                    +------v------+
                    | PostgreSQL  |
                    +-------------+

3.2 Architecture Components
API Server

Dibangun menggunakan Rust Axum.

Tanggung jawab:

HTTP REST API.
Authentication.
Authorization.
Device management.
Monitoring data API.
Dashboard API.
WebSocket connection.
Alert management.
SNMP Monitoring Worker

Dibangun menggunakan Rust dan Tokio sebagai proses independen.

Tanggung jawab:

Scheduled polling.
SNMP communication.
Device discovery.
Interface discovery.
Traffic collection.
Device availability checking.
Metrics calculation.
Metrics persistence.
Alert evaluation.
Frontend

Dibangun menggunakan React.js dan TypeScript.

Tanggung jawab:

Dashboard.
Device management.
Interface monitoring.
Traffic visualization.
Alert management.
Historical reporting.
Network topology visualization.
Database

PostgreSQL digunakan sebagai pusat penyimpanan:

Device inventory.
SNMP credentials.
Interface information.
Historical metrics.
Device metrics.
Alerts.
User information.
Monitoring configuration.
4. SNMP MONITORING SPECIFICATION
4.1 Supported SNMP Versions
Version	Support	Usage
SNMP v1	Optional	Legacy devices
SNMP v2c	Yes	Basic monitoring
SNMP v3	Yes	Production security

SNMP v3 direkomendasikan untuk lingkungan production.

4.2 Standard SNMP OIDs
System Information
Information	OID
System Description	1.3.6.1.2.1.1.1.0
System Object ID	1.3.6.1.2.1.1.2.0
System Uptime	1.3.6.1.2.1.1.3.0
System Contact	1.3.6.1.2.1.1.4.0
System Name	1.3.6.1.2.1.1.5.0
System Location	1.3.6.1.2.1.1.6.0