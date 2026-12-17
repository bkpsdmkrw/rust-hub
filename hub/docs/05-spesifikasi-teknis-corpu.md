# Spesifikasi Teknis — Karawang Corpu

**Implementasi aplikasi bisnis di atas stack yang sama dengan BKPSDM HUB**

| | |
|---|---|
| Versi | 1.0 |
| Tanggal | 9 Desember 2026 |
| Status | Draft teknis untuk implementasi |
| Prasyarat | `00-keputusan-arsitektur.md` (ADR-001…014), `03-prd-karawang-corpu.md` |
| Dokumen terkait | `01-design-system.md`, `02-prd-bkpsdm-hub.md`, `04-spesifikasi-teknis-hub.md` |

Dokumen ini menerjemahkan PRD Corpu menjadi keputusan implementasi: skema database yang sudah
dieksekusi, penegakan state machine di database, alur login, klien HUB, RBAC, object storage, layar,
pengujian, dan urutan pekerjaan. Semua yang ditandai **[Terverifikasi]** diuji pada PostgreSQL 18.7 lokal
atau dibaca dari dokumen/kode yang ada. Yang ditandai **[Desain]** adalah pilihan implementasi, bukan
kewajiban regulasi.

---

## Bagian A — Prinsip yang mengikat

| Sumber | Konsekuensi teknis |
|---|---|
| ADR-001 | Corpu **tidak** memanggil SIM-ASN, SOTK, TALENTA, atau SSO Pemkab. Semua lewat HUB |
| ADR-003 | Modular monolith; modul tidak membaca tabel modul lain langsung |
| ADR-005 | Tidak ada endpoint/kredensial integrasi di source atau `.env`; hanya bootstrap infra |
| ADR-006 | Tidak ada aktor, role, atau langkah approval Bappeda/Bapperida |
| ADR-007 | UI hanya memakai token dan komponen BKPSDM UI Kit |
| ADR-009 | `employees`, `organizations`, `positions` adalah cermin; sumber kebenaran di hulu |
| ADR-011 | Berkas disimpan di object storage Corpu; tidak ada permintaan berkas ke HUB |
| ADR-014 | Login lewat OAuth broker HUB; Corpu tidak menyimpan password ASN |

**Non-goals.** Corpu tidak menjadi identity provider, tidak menyimpan kredensial sistem eksternal, tidak
menjadi sumber data induk ASN, dan tidak menyediakan penyimpanan berkas untuk aplikasi lain.

---

## Bagian B — Arsitektur aplikasi

### B.1 Permukaan framework yang dipakai

Stack: `laravel-rust` **0.3.0** (pin persis, `Cargo.lock` di-commit), Inertia + Svelte 5, PostgreSQL 18.

| Kebutuhan | Permukaan |
|---|---|
| Model & query | derive `Model`, `db` (pool PostgreSQL) |
| HTTP keluar | `http::client` |
| Enkripsi | `crypt::Encrypter` + `APP_KEY` / `APP_PREVIOUS_KEYS` |
| Antrean | `queue` (job sinkronisasi, notifikasi, outbox) |
| Routing | `routing` (web Inertia + `/api` internal + console) |
| Template | `inertia` + `minijinja` (halaman error/email) |
| UI | `bkpsdm-ui-kit` (Rust) + `@bkpsdm/ui-kit-svelte` |

Tidak ada akses database mentah dari handler. Handler memanggil `actions/`; `actions/` memakai model
modulnya sendiri.

### B.2 Struktur crate

```
corpu/
├── Cargo.toml                     # laravel-rust = "=0.3.0"
├── Cargo.lock                     # wajib di-commit
├── config/
│   ├── app.toml
│   ├── database.toml
│   └── storage.toml               # endpoint/bucket/region, tanpa secret
├── database/
│   ├── migrations/                # SQL bernomor, dijalankan berurutan
│   │   ├── 0001_master_data.sql
│   │   ├── 0002_competency.sql
│   │   ├── 0003_identity_audit.sql
│   │   ├── 0004_planning.sql
│   │   ├── 0005_learning.sql
│   │   ├── 0006_knowledge.sql
│   │   ├── 0007_attachments.sql
│   │   ├── 0008_triggers.sql
│   │   └── 0009_views_seed.sql
│   └── fixtures/                  # respons SIM-ASN tersanitasi
├── src/
│   ├── main.rs
│   ├── bootstrap.rs
│   ├── routes/
│   │   ├── web.rs                 # Inertia
│   │   ├── api.rs                 # webhook masuk, health
│   │   └── console.rs             # sync, reindex, reencrypt
│   ├── http/
│   │   ├── middleware/
│   │   │   ├── handle_inertia_requests.rs
│   │   │   ├── authenticate_session.rs
│   │   │   ├── require_permission.rs
│   │   │   ├── enforce_org_scope.rs
│   │   │   ├── verify_csrf.rs
│   │   │   └── redact_secrets.rs
│   │   └── handlers/
│   │       ├── auth/              # login, callback, logout
│   │       ├── dashboard/
│   │       ├── competency/        # standar, profil, self-assessment
│   │       ├── planning/          # hcdp, idp, portofolio
│   │       ├── learning/          # program, kelas, peserta, sertifikat
│   │       ├── knowledge/
│   │       ├── evaluation/
│   │       ├── admin/             # pengguna, role, master data, audit
│   │       └── api/
│   ├── modules/
│   │   ├── identity/              # users, roles, sessions
│   │   ├── masterdata/            # employees, organizations, positions, sync
│   │   ├── competency/            # competencies, levels, stds, assessments
│   │   ├── planning/              # hcdp, idp, dialogs, program_needs
│   │   ├── learning/              # programs, classes, participants, certificates
│   │   ├── knowledge/             # articles, communities
│   │   ├── evaluation/            # evaluations, maturity
│   │   └── shared/                # audit, workflow, notification, reporting
│   ├── models/
│   ├── actions/
│   ├── jobs/
│   │   ├── sync_hub_resource.rs
│   │   ├── process_webhook_event.rs
│   │   ├── deliver_outbox.rs
│   │   └── expire_certifications.rs
│   ├── hub/
│   │   ├── client.rs              # token aplikasi + HTTP
│   │   ├── token_cache.rs         # in-memory, TTL 3600 - 60s
│   │   ├── pagination.rs          # loop aman
│   │   ├── resources.rs           # employees, organizations, positions
│   │   └── signature.rs           # verifikasi webhook HMAC
│   ├── storage/
│   │   ├── s3.rs                  # presign PUT/GET
│   │   └── policy.rs              # allowlist MIME + ukuran
│   └── support/
│       ├── rbac.rs
│       ├── workflow.rs            # SET LOCAL app.actor_user_id
│       └── validation.rs
└── resources/
    ├── js/
    │   ├── app.ts
    │   ├── pages/                 # satu folder per domain
    │   ├── components/
    │   └── lib/
    └── css/app.css
```

### B.3 Batas modul

| Modul | Tabel yang dimiliki | Boleh memanggil |
|---|---|---|
| identity | `users`, `roles`, `role_permissions`, `user_roles`, `user_sessions` | masterdata (baca) |
| masterdata | `employees`, `organizations`, `positions`, `hub_sync_runs`, `webhook_endpoints`, `webhook_events` | – |
| competency | `competencies`, `competency_indicators`, `competency_levels`, `job_competency_stds`, `employee_competencies` | masterdata (baca) |
| planning | `hcdp*`, `idp*`, `performance_dialogs`, `program_needs` | masterdata, competency (baca) |
| learning | `learning_programs`, `curricula`, `classes`, `participants`, `learning_activities`, `certifications` | planning (baca), competency |
| knowledge | `knowledge_items`, `communities`, `community_members` | competency, identity |
| evaluation | `evaluations`, `maturity_assessments` | learning, planning (baca) |
| shared | `audit_events`, `workflow_transitions`, `notifications`, `outbox_events`, `attachments` | semua lewat API internal |

Aturan keras: modul `planning` tidak menulis `employees`; modul `learning` tidak mengubah `idp`; modul
`shared` tidak mengetahui aturan bisnis perencanaan. Pelanggaran = perubahan desain, bukan sekadar kode.

### B.4 Urutan middleware

```
request
  → handle_inertia_requests
  → verify_csrf            (non-GET)
  → authenticate_session   (kecuali /auth/*, /webhook/*, /health)
  → require_permission     (per route)
  → enforce_org_scope      (untuk route ber-organization_id)
  → handler
```

Middleware audit dipasang di `actions/`, bukan di route, agar perubahan status dari job juga tercatat.

---

## Bagian C — Skema database

Skema di bawah **dieksekusi nyata** pada PostgreSQL 18.7: 42 tabel, 3 view, 0 error. Semua id memakai
`uuidv7()` bawaan PostgreSQL 18.

```sql
-- ============================================================
-- Karawang Corpu — skema PostgreSQL 18
-- Semua id aplikasi memakai uuidv7() bawaan PostgreSQL 18.
-- ============================================================

-- ---------- Master data (cermin dari HUB; bukan sumber kebenaran) ----------
CREATE TABLE organizations (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    external_id     text NOT NULL UNIQUE,          -- kode/id SOTK
    code            text NOT NULL,
    name            text NOT NULL,
    parent_id       uuid REFERENCES organizations(id),
    type            text,                          -- 'opd','unit','sekretariat'
    synced_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON organizations (parent_id);

CREATE TABLE positions (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    external_id     text NOT NULL UNIQUE,
    code            text NOT NULL,
    name            text NOT NULL,
    organization_id uuid REFERENCES organizations(id),
    synced_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON positions (organization_id);

CREATE TABLE employees (
    id                  uuid PRIMARY KEY DEFAULT uuidv7(),
    external_id         text NOT NULL UNIQUE,       -- UUID SIM-ASN, kunci idempoten
    employee_number     text,                      -- NIP; boleh NULL
    employee_type       text NOT NULL
                        CHECK (employee_type IN ('pns','pppk','pppk_pw')),
    full_name           text NOT NULL,
    position_id         uuid REFERENCES positions(id),
    organization_id     uuid REFERENCES organizations(id),
    employment_status   text NOT NULL DEFAULT 'active',
    source_updated_at   timestamptz,
    synced_at           timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT employees_active_status
        CHECK (employment_status IN ('active','inactive','retired','unknown'))
);
CREATE INDEX ON employees (organization_id);
CREATE INDEX ON employees (position_id);
CREATE INDEX ON employees (employee_number) WHERE employee_number IS NOT NULL;

-- ---------- Referensi strategis (rujukan, bukan objek persetujuan) ----------
CREATE TABLE strategic_goals (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    code            text NOT NULL UNIQUE,
    name            text NOT NULL,
    description     text,
    source          text NOT NULL,                 -- 'rpjmd','renstra','lain'
    source_version  text,
    effective_from  date NOT NULL,
    active          boolean NOT NULL DEFAULT true,
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE priority_programs (
    id                  uuid PRIMARY KEY DEFAULT uuidv7(),
    strategic_goal_id   uuid NOT NULL REFERENCES strategic_goals(id),
    code                text NOT NULL,
    name                text NOT NULL,
    opd_id              uuid REFERENCES organizations(id),
    source              text NOT NULL,
    effective_from      date NOT NULL,
    UNIQUE (strategic_goal_id, code)
);

-- ---------- Kompetensi ----------
CREATE TABLE competencies (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    code            text NOT NULL UNIQUE,
    name            text NOT NULL,
    type            text NOT NULL CHECK (type IN ('core','generic','technical')),
    description     text,
    active          boolean NOT NULL DEFAULT true,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE competency_indicators (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    competency_id   uuid NOT NULL REFERENCES competencies(id) ON DELETE CASCADE,
    code            text NOT NULL,
    description     text NOT NULL,
    level           smallint,                      -- opsional: indikator bisa khas per level
    UNIQUE (competency_id, code)
);

CREATE TABLE competency_levels (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    competency_id   uuid NOT NULL REFERENCES competencies(id) ON DELETE CASCADE,
    level           smallint NOT NULL CHECK (level BETWEEN 1 AND 10),
    descriptor      text NOT NULL,
    UNIQUE (competency_id, level)
);

ALTER TABLE competency_indicators
    ADD CONSTRAINT competency_indicators_level_fk
    FOREIGN KEY (competency_id, level)
    REFERENCES competency_levels (competency_id, level);

CREATE TABLE job_competency_stds (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    position_id     uuid NOT NULL REFERENCES positions(id) ON DELETE CASCADE,
    competency_id   uuid NOT NULL REFERENCES competencies(id),
    required_level  smallint NOT NULL,
    version         integer NOT NULL DEFAULT 1,
    effective_from  date NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (position_id, competency_id, version),
    FOREIGN KEY (competency_id, required_level)
        REFERENCES competency_levels (competency_id, level)
);

CREATE TABLE employee_competencies (
    id                  uuid PRIMARY KEY DEFAULT uuidv7(),
    employee_id         uuid NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    competency_id       uuid NOT NULL REFERENCES competencies(id),
    level               smallint NOT NULL,
    source              text NOT NULL
                        CHECK (source IN ('self','atasan','asesmen','sertifikat','rpl')),
    method              text NOT NULL
                        CHECK (method IN ('self_assessment','observation','test','portfolio','certificate','rpl')),
    validation_status   text NOT NULL DEFAULT 'unvalidated'
                        CHECK (validation_status IN ('unvalidated','pending','validated','rejected')),
    assessed_at         timestamptz NOT NULL,
    validated_by        uuid,                      -- FK users(id), ditambahkan setelah users
    evidence_ref        text,
    created_at          timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT employee_competencies_self_never_validated
        CHECK (NOT (source = 'self' AND validation_status = 'validated')),
    FOREIGN KEY (competency_id, level)
        REFERENCES competency_levels (competency_id, level)
);
CREATE INDEX ON employee_competencies (employee_id, competency_id, assessed_at DESC);

-- ---------- Identitas, akses, audit ----------
CREATE TABLE roles (
    id          uuid PRIMARY KEY DEFAULT uuidv7(),
    code        text NOT NULL UNIQUE,
    name        text NOT NULL,
    is_system   boolean NOT NULL DEFAULT false
);

CREATE TABLE users (
    id                  uuid PRIMARY KEY DEFAULT uuidv7(),
    hub_user_id         text NOT NULL UNIQUE,       -- users/me.id (ADR-014)
    sim_asn_user_id     text UNIQUE,
    employee_id         uuid UNIQUE REFERENCES employees(id),
    email               text,
    full_name           text NOT NULL,
    status              text NOT NULL DEFAULT 'active'
                        CHECK (status IN ('active','suspended')),
    last_login_at       timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE employee_competencies
    ADD CONSTRAINT employee_competencies_validated_by_fk
    FOREIGN KEY (validated_by) REFERENCES users(id);

CREATE TABLE role_permissions (
    role_id     uuid NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission  text NOT NULL,
    PRIMARY KEY (role_id, permission)
);

CREATE TABLE user_roles (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    user_id         uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id         uuid NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    organization_id uuid REFERENCES organizations(id),
    granted_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE NULLS NOT DISTINCT (user_id, role_id, organization_id)
);

CREATE TABLE user_sessions (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    user_id         uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash      text NOT NULL UNIQUE,           -- sha256(id cookie)
    ip              inet,
    user_agent      text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    last_seen_at    timestamptz NOT NULL DEFAULT now(),
    expires_at      timestamptz NOT NULL
);
CREATE INDEX ON user_sessions (user_id, expires_at);

CREATE TABLE audit_events (
    id              bigserial PRIMARY KEY,
    actor_user_id   uuid REFERENCES users(id),
    actor_type      text NOT NULL DEFAULT 'user'
                    CHECK (actor_type IN ('user','system','integration')),
    action          text NOT NULL,
    target_type     text NOT NULL,
    target_id       text NOT NULL,
    changes         jsonb,
    ip              inet,
    correlation_id  text,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON audit_events (target_type, target_id, created_at DESC);
CREATE INDEX ON audit_events (actor_user_id, created_at DESC);

CREATE TABLE workflow_rules (
    entity      text NOT NULL,
    from_status text NOT NULL,
    to_status   text NOT NULL,
    permission  text NOT NULL,
    PRIMARY KEY (entity, from_status, to_status)
);

INSERT INTO workflow_rules (entity, from_status, to_status, permission) VALUES
('hcdp', 'draft',        'diajukan',    'hcdp.submit'),
('hcdp', 'diajukan',     'terverifikasi','hcdp.verify'),
('hcdp', 'diajukan',     'draft',       'hcdp.return'),
('hcdp', 'terverifikasi','final',       'hcdp.consolidate'),
('hcdp', 'final',        'berlaku',     'hcdp.approve'),
('hcdp', 'berlaku',      'digantikan',  'hcdp.amend'),
('idp',  'draft',        'dinilai',     'idp.self_assess'),
('idp',  'dinilai',      'direview',    'idp.review'),
('idp',  'direview',     'disepakati',  'idp.agree'),
('idp',  'direview',     'draft',       'idp.return'),
('idp',  'disepakati',   'terverifikasi','idp.verify'),
('idp',  'disepakati',   'draft',       'idp.revise'),
('idp',  'terverifikasi','berjalan',    'idp.approve'),
('idp',  'berjalan',     'selesai',     'idp.close'),
('learning_programs', 'draft',    'diajukan',  'program.submit'),
('learning_programs', 'diajukan', 'disetujui', 'program.approve'),
('learning_programs', 'diajukan', 'draft',     'program.return'),
('learning_programs', 'disetujui','berjalan',  'program.start'),
('learning_programs', 'berjalan', 'selesai',   'program.finish'),
('learning_programs', 'draft',    'dibatalkan','program.cancel'),
('learning_programs', 'diajukan', 'dibatalkan','program.cancel'),
('learning_programs', 'disetujui','dibatalkan','program.cancel'),
('classes', 'draft',   'dibuka',    'class.open'),
('classes', 'dibuka',  'berjalan',  'class.start'),
('classes', 'berjalan','selesai',   'class.finish'),
('classes', 'draft',   'dibatalkan','class.cancel'),
('classes', 'dibuka',  'dibatalkan','class.cancel');

CREATE TABLE workflow_transitions (
    id              bigserial PRIMARY KEY,
    entity          text NOT NULL,
    entity_id       uuid NOT NULL,
    from_status     text NOT NULL,
    to_status       text NOT NULL,
    actor_user_id   uuid REFERENCES users(id),
    reason          text,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON workflow_transitions (entity, entity_id, created_at DESC);

CREATE TABLE notifications (
    id          uuid PRIMARY KEY DEFAULT uuidv7(),
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    type        text NOT NULL,
    payload     jsonb NOT NULL DEFAULT '{}',
    read_at     timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON notifications (user_id, read_at, created_at DESC);

CREATE TABLE outbox_events (
    id            bigserial PRIMARY KEY,
    event_type    text NOT NULL,
    payload       jsonb NOT NULL,
    available_at  timestamptz NOT NULL DEFAULT now(),
    processed_at  timestamptz,
    attempts      integer NOT NULL DEFAULT 0,
    last_error    text,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON outbox_events (processed_at, available_at);

CREATE TABLE webhook_events (
    id            bigserial PRIMARY KEY,
    event_id      text NOT NULL UNIQUE,             -- idempotensi kiriman HUB
    type          text NOT NULL,
    payload       jsonb NOT NULL,
    received_at   timestamptz NOT NULL DEFAULT now(),
    processed_at  timestamptz,
    error         text
);

CREATE TABLE webhook_endpoints (
    id                  uuid PRIMARY KEY DEFAULT uuidv7(),
    hub_subscription_id text NOT NULL UNIQUE,
    name                text NOT NULL,
    secret_encrypted    text NOT NULL,             -- `crypt::Encrypter`, bukan plaintext
    active              boolean NOT NULL DEFAULT true,
    created_at          timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE hub_sync_runs (
    id            uuid PRIMARY KEY DEFAULT uuidv7(),
    resource      text NOT NULL,                   -- 'employees','organizations',...
    mode          text NOT NULL CHECK (mode IN ('full','incremental')),
    status        text NOT NULL
                  CHECK (status IN ('running','succeeded','failed','partial')),
    cursor        text,
    read_count    integer NOT NULL DEFAULT 0,
    applied_count integer NOT NULL DEFAULT 0,
    started_at    timestamptz NOT NULL DEFAULT now(),
    finished_at   timestamptz,
    error         text
);
CREATE INDEX ON hub_sync_runs (resource, started_at DESC);

-- ---------- Perencanaan: HCDP ----------
CREATE TABLE hcdp (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    year            integer NOT NULL CHECK (year BETWEEN 2000 AND 2100),
    version         integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','diajukan','terverifikasi','final','berlaku','digantikan')),
    supersedes_id   uuid REFERENCES hcdp(id),
    superseded_by_id uuid REFERENCES hcdp(id),
    created_by      uuid NOT NULL REFERENCES users(id),
    submitted_at    timestamptz,
    verified_by     uuid REFERENCES users(id),
    verified_at     timestamptz,
    consolidated_by uuid REFERENCES users(id),
    consolidated_at timestamptz,
    approved_by     uuid REFERENCES users(id),
    approved_at     timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (year, version),
    CONSTRAINT hcdp_supersede_consistency
        CHECK ((supersedes_id IS NULL) = (version = 1)),
    CONSTRAINT hcdp_separation_of_duties
        CHECK (approved_by IS NULL OR consolidated_by IS NULL OR approved_by <> consolidated_by)
);
CREATE UNIQUE INDEX hcdp_one_active_per_year ON hcdp (year) WHERE status = 'berlaku';

CREATE TABLE hcdp_items (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    hcdp_id         uuid NOT NULL REFERENCES hcdp(id) ON DELETE CASCADE,
    organization_id uuid REFERENCES organizations(id),
    competency_id   uuid NOT NULL REFERENCES competencies(id),
    priority        smallint NOT NULL CHECK (priority BETWEEN 1 AND 5),
    rationale       text NOT NULL,
    strategic_goal_id uuid REFERENCES strategic_goals(id),
    UNIQUE NULLS NOT DISTINCT (hcdp_id, organization_id, competency_id)
);

CREATE TABLE hcdp_targets (
    id                  uuid PRIMARY KEY DEFAULT uuidv7(),
    hcdp_item_id        uuid NOT NULL REFERENCES hcdp_items(id) ON DELETE CASCADE,
    year                integer NOT NULL,
    target_participants integer NOT NULL DEFAULT 0 CHECK (target_participants >= 0),
    target_level        smallint CHECK (target_level BETWEEN 1 AND 10),
    UNIQUE (hcdp_item_id, year)
);

-- ---------- Perencanaan: IDP ----------
CREATE TABLE idp (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    employee_id     uuid NOT NULL REFERENCES employees(id),
    period_year     integer NOT NULL CHECK (period_year BETWEEN 2000 AND 2100),
    version         integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','dinilai','direview','disepakati','terverifikasi','berjalan','selesai')),
    supervisor_employee_id uuid REFERENCES employees(id),
    supersedes_id   uuid REFERENCES idp(id),
    agreed_at       timestamptz,
    verified_by     uuid REFERENCES users(id),
    verified_at     timestamptz,
    approved_by     uuid REFERENCES users(id),
    approved_at     timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (employee_id, period_year, version),
    CONSTRAINT idp_supervisor_not_self
        CHECK (supervisor_employee_id IS NULL OR supervisor_employee_id <> employee_id)
);
CREATE INDEX ON idp (employee_id, period_year, status);

CREATE TABLE idp_items (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    idp_id          uuid NOT NULL REFERENCES idp(id) ON DELETE CASCADE,
    competency_id   uuid NOT NULL REFERENCES competencies(id),
    current_level   smallint NOT NULL,
    target_level    smallint NOT NULL,
    gap             smallint GENERATED ALWAYS AS (target_level - current_level) STORED,
    priority        smallint NOT NULL DEFAULT 3 CHECK (priority BETWEEN 1 AND 5),
    method          text NOT NULL CHECK (method IN ('experiential','social','formal')),
    plan_start      date,
    plan_end        date,
    performance_goal text,
    result_level    smallint,
    evaluation_note text,
    UNIQUE (idp_id, competency_id),
    FOREIGN KEY (competency_id, current_level)
        REFERENCES competency_levels (competency_id, level),
    FOREIGN KEY (competency_id, target_level)
        REFERENCES competency_levels (competency_id, level),
    CONSTRAINT idp_items_plan_order
        CHECK (plan_start IS NULL OR plan_end IS NULL OR plan_start <= plan_end)
);

CREATE TABLE performance_dialogs (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    employee_id     uuid NOT NULL REFERENCES employees(id),
    supervisor_employee_id uuid NOT NULL REFERENCES employees(id),
    period          text NOT NULL,                 -- '2027-Q1'
    held_at         timestamptz NOT NULL,
    notes           text NOT NULL,
    outcome         text,
    idp_id          uuid REFERENCES idp(id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    CHECK (supervisor_employee_id <> employee_id)
);

-- ---------- Pembelajaran ----------
CREATE TABLE learning_programs (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    code            text NOT NULL UNIQUE,
    name            text NOT NULL,
    academy         text,
    method          text NOT NULL CHECK (method IN ('experiential','social','formal','blended')),
    competency_id   uuid REFERENCES competencies(id),
    owner_org_id    uuid REFERENCES organizations(id),
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','diajukan','disetujui','berjalan','selesai','dibatalkan')),
    created_by      uuid NOT NULL REFERENCES users(id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE program_needs (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    program_id      uuid NOT NULL REFERENCES learning_programs(id) ON DELETE CASCADE,
    source_type     text NOT NULL CHECK (source_type IN ('hcdp','idp')),
    source_id       uuid NOT NULL,
    note            text,
    UNIQUE (program_id, source_type, source_id)
);
CREATE INDEX ON program_needs (source_type, source_id);


CREATE TABLE curricula (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    program_id      uuid NOT NULL REFERENCES learning_programs(id) ON DELETE CASCADE,
    version         integer NOT NULL DEFAULT 1,
    objectives      text NOT NULL,
    duration_hours  numeric(5,1) CHECK (duration_hours > 0),
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (program_id, version)
);

CREATE TABLE classes (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    program_id      uuid NOT NULL REFERENCES learning_programs(id) ON DELETE CASCADE,
    code            text NOT NULL UNIQUE,
    start_date      date NOT NULL,
    end_date        date NOT NULL,
    mode            text NOT NULL CHECK (mode IN ('online','offline','hybrid')),
    capacity        integer CHECK (capacity > 0),
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','dibuka','berjalan','selesai','dibatalkan')),
    CHECK (start_date <= end_date)
);

CREATE TABLE participants (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    class_id        uuid NOT NULL REFERENCES classes(id) ON DELETE CASCADE,
    employee_id     uuid NOT NULL REFERENCES employees(id),
    status          text NOT NULL DEFAULT 'terdaftar'
                    CHECK (status IN ('terdaftar','hadir','lulus','tidak_lulus','mengundurkan_diri')),
    score           numeric(5,2),
    completed_at    timestamptz,
    UNIQUE (class_id, employee_id),
    CHECK (score IS NULL OR (score >= 0 AND score <= 100))
);

CREATE TABLE learning_activities (
    id                  uuid PRIMARY KEY DEFAULT uuidv7(),
    employee_id         uuid NOT NULL REFERENCES employees(id),
    method              text NOT NULL CHECK (method IN ('experiential','social','formal')),
    title               text NOT NULL,
    provider            text,
    program_id          uuid REFERENCES learning_programs(id),
    started_at          date NOT NULL,
    finished_at         date,
    evidence_ref        text,
    validation_status   text NOT NULL DEFAULT 'unvalidated'
                        CHECK (validation_status IN ('unvalidated','pending','validated','rejected')),
    validated_by        uuid REFERENCES users(id),
    validated_at        timestamptz,
    CHECK (finished_at IS NULL OR finished_at >= started_at),
    CHECK (validation_status <> 'validated' OR validated_by IS NOT NULL)
);
CREATE INDEX ON learning_activities (employee_id, started_at DESC);

CREATE TABLE certifications (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    employee_id     uuid NOT NULL REFERENCES employees(id),
    competency_id   uuid REFERENCES competencies(id),
    issuer          text NOT NULL,
    number          text,
    issued_at       date NOT NULL,
    expires_at      date,
    recognition_type text NOT NULL CHECK (recognition_type IN ('training','rpl')),
    evidence_ref    text,
    verified_by     uuid REFERENCES users(id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    CHECK (expires_at IS NULL OR expires_at >= issued_at)
);

CREATE TABLE evaluations (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    subject_type    text NOT NULL CHECK (subject_type IN ('program','class','employee','organization','corpu')),
    subject_id      uuid NOT NULL,
    level           text NOT NULL CHECK (level IN ('learning','individual','organization')),
    instrument      text NOT NULL,
    score           numeric(6,2),
    evidence_ref    text,
    evaluated_at    date NOT NULL,
    created_by      uuid NOT NULL REFERENCES users(id)
);

CREATE TABLE maturity_assessments (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    period          text NOT NULL,                 -- '2027'
    element         smallint NOT NULL CHECK (element BETWEEN 1 AND 7),
    score           numeric(3,1) NOT NULL CHECK (score BETWEEN 1 AND 5),
    evidence_ref    text NOT NULL,
    assessed_by     uuid NOT NULL REFERENCES users(id),
    assessed_at     date NOT NULL,
    UNIQUE (period, element)
);

-- ---------- Pengetahuan & komunitas ----------
CREATE TABLE knowledge_items (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    title           text NOT NULL,
    slug            text NOT NULL UNIQUE,
    body_ref        text NOT NULL,                 -- object key, bukan isi
    author_user_id  uuid NOT NULL REFERENCES users(id),
    competency_id   uuid REFERENCES competencies(id),
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','dikurasi','terbit','kedaluwarsa')),
    curated_by      uuid REFERENCES users(id),
    published_at    timestamptz,
    expires_at      date,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE communities (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    name            text NOT NULL UNIQUE,
    competency_id   uuid REFERENCES competencies(id),
    coordinator_user_id uuid REFERENCES users(id),
    status          text NOT NULL DEFAULT 'active' CHECK (status IN ('active','inactive')),
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE community_members (
    community_id    uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    employee_id     uuid NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    role            text NOT NULL DEFAULT 'anggota' CHECK (role IN ('anggota','koordinator','mentor')),
    joined_at       timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (community_id, employee_id)
);

-- ---------- Berkas (metadata saja; byte di object storage Corpu) ----------
CREATE TABLE attachments (
    id              uuid PRIMARY KEY DEFAULT uuidv7(),
    owner_type      text NOT NULL
                    CHECK (owner_type IN ('idp_item','learning_activity','certification','knowledge_item','hcdp_item','evaluation')),
    owner_id        uuid NOT NULL,
    filename        text NOT NULL,
    mime_type       text NOT NULL,
    size_bytes      bigint NOT NULL CHECK (size_bytes > 0 AND size_bytes <= 26214400),  -- 25 MB
    storage_key     text NOT NULL UNIQUE,
    checksum_sha256 text NOT NULL,
    uploaded_by     uuid NOT NULL REFERENCES users(id),
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON attachments (owner_type, owner_id);

-- ============================================================
-- Trigger: transisi status, imutabilitas, append-only, traceability
-- ============================================================
CREATE FUNCTION enforce_workflow() RETURNS trigger AS $$
BEGIN
    IF NEW.status IS DISTINCT FROM OLD.status THEN
        IF NOT EXISTS (
            SELECT 1 FROM workflow_rules r
             WHERE r.entity = TG_TABLE_NAME
               AND r.from_status = OLD.status
               AND r.to_status = NEW.status
        ) THEN
            RAISE EXCEPTION 'transisi % tidak diizinkan: % -> %',
                TG_TABLE_NAME, OLD.status, NEW.status
                USING ERRCODE = 'check_violation';
        END IF;

        INSERT INTO workflow_transitions (entity, entity_id, from_status, to_status, actor_user_id, reason)
        VALUES (
            TG_TABLE_NAME,
            OLD.id,
            OLD.status,
            NEW.status,
            nullif(current_setting('app.actor_user_id', true), '')::uuid,
            nullif(current_setting('app.transition_reason', true), '')
        );
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER zz_enforce_workflow_hcdp
    BEFORE UPDATE ON hcdp
    FOR EACH ROW EXECUTE FUNCTION enforce_workflow();

CREATE TRIGGER zz_enforce_workflow_idp
    BEFORE UPDATE ON idp
    FOR EACH ROW EXECUTE FUNCTION enforce_workflow();

CREATE TRIGGER zz_enforce_workflow_program
    BEFORE UPDATE ON learning_programs
    FOR EACH ROW EXECUTE FUNCTION enforce_workflow();

CREATE TRIGGER zz_enforce_workflow_class
    BEFORE UPDATE ON classes
    FOR EACH ROW EXECUTE FUNCTION enforce_workflow();

-- HCDP yang berlaku tidak boleh diubah; hanya boleh digantikan versi baru.
CREATE FUNCTION lock_hcdp_berlaku() RETURNS trigger AS $$
BEGIN
    IF OLD.status = 'berlaku' THEN
        IF NEW.status = 'digantikan' AND NEW.superseded_by_id IS NOT NULL THEN
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'HCDP % berstatus berlaku dan tidak boleh diubah; buat amandemen', OLD.id
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER zzz_lock_hcdp_berlaku
    BEFORE UPDATE ON hcdp
    FOR EACH ROW EXECUTE FUNCTION lock_hcdp_berlaku();

-- Traceability wajib sebelum program diajukan/disetujui.
CREATE FUNCTION check_program_traceability() RETURNS trigger AS $$
BEGIN
    IF NEW.status IN ('diajukan','disetujui','berjalan','selesai') THEN
        IF NEW.competency_id IS NULL THEN
            RAISE EXCEPTION 'program % belum terhubung ke kompetensi', NEW.id
                USING ERRCODE = 'check_violation';
        END IF;
        IF NOT EXISTS (SELECT 1 FROM program_needs pn WHERE pn.program_id = NEW.id) THEN
            RAISE EXCEPTION 'program % belum memiliki kebutuhan (HCDP/IDP)', NEW.id
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER zz_check_program_traceability
    BEFORE INSERT OR UPDATE OF status ON learning_programs
    FOR EACH ROW EXECUTE FUNCTION check_program_traceability();

-- Audit dan riwayat transisi bersifat append-only.
CREATE FUNCTION forbid_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION '% bersifat append-only', TG_TABLE_NAME USING ERRCODE = 'check_violation';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER audit_events_append_only
    BEFORE UPDATE OR DELETE ON audit_events
    FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

CREATE TRIGGER workflow_transitions_append_only
    BEFORE UPDATE OR DELETE ON workflow_transitions
    FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

-- ============================================================
-- Seed peran sistem
-- ============================================================
INSERT INTO roles (code, name, is_system) VALUES
('admin_sistem',        'Admin Sistem', true),
('dewan_pengarah',      'Dewan Pengarah Pembelajaran', true),
('clo',                 'Chief Learning Officer / BKPSDM', true),
('cgs',                 'Koordinator Kelompok Keahlian', true),
('kelompok_keahlian',   'Kelompok Keahlian', true),
('kepala_opd',          'Kepala OPD', true),
('pengelola_opd',       'Pengelola Pembelajaran OPD', true),
('atasan',              'Atasan Langsung', true),
('pegawai',             'Pegawai ASN', true),
('pengelola_pembelajaran', 'Pengelola Pembelajaran', true);

-- ============================================================
-- View pelaporan
-- ============================================================
CREATE VIEW v_employee_gap AS
WITH latest AS (
    SELECT DISTINCT ON (employee_id, competency_id)
           employee_id, competency_id, level, validation_status, assessed_at
      FROM employee_competencies
     ORDER BY employee_id, competency_id, assessed_at DESC
)
SELECT e.id              AS employee_id,
       e.full_name,
       e.organization_id,
       p.id              AS position_id,
       jcs.competency_id,
       jcs.required_level,
       COALESCE(l.level, 0) AS current_level,
       jcs.required_level - COALESCE(l.level, 0) AS gap,
       l.validation_status
  FROM employees e
  JOIN positions p ON p.id = e.position_id
  JOIN job_competency_stds jcs ON jcs.position_id = p.id
  LEFT JOIN latest l
    ON l.employee_id = e.id AND l.competency_id = jcs.competency_id
 WHERE e.employment_status = 'active';

CREATE VIEW v_program_traceability AS
SELECT p.id,
       p.code,
       p.name,
       p.status,
       p.competency_id,
       (SELECT count(*) FROM program_needs pn WHERE pn.program_id = p.id)                       AS need_count,
       (SELECT count(DISTINCT pn.source_type) FROM program_needs pn WHERE pn.program_id = p.id) AS source_types,
       (SELECT count(*) FROM program_needs pn
         JOIN hcdp_items hi ON pn.source_type = 'hcdp' AND hi.id = pn.source_id
        WHERE pn.program_id = p.id)                                                              AS hcdp_items,
       (SELECT count(*) FROM program_needs pn
         JOIN idp i ON pn.source_type = 'idp' AND i.id = pn.source_id
        WHERE pn.program_id = p.id)                                                              AS idp_docs
  FROM learning_programs p;

CREATE VIEW v_idp_status AS
SELECT i.id,
       i.employee_id,
       e.full_name,
       i.period_year,
       i.version,
       i.status,
       (SELECT count(*) FROM idp_items ii WHERE ii.idp_id = i.id)                       AS item_count,
       (SELECT count(*) FROM idp_items ii WHERE ii.idp_id = i.id AND ii.gap > 0)        AS gap_items,
       (SELECT coalesce(sum(ii.gap), 0) FROM idp_items ii WHERE ii.idp_id = i.id)       AS total_gap
  FROM idp i
  JOIN employees e ON e.id = i.employee_id;
```

### C.1 Catatan skema

1. **`employees.employee_type` dibatasi CHECK** `pns`/`pppk`/`pppk_pw`. Ini pertahanan berlapis: bahkan
   bila sinkronisasi salah, `politisi` tidak dapat masuk database Corpu.
2. **`employee_number` dan relasi organisasi nullable.** Tidak ada `NOT NULL` pada `employee_number`,
   `organization_id`, `position_id` (kontrak SIM-ASN 9 Des 2026).
3. **`gap` adalah generated column** `target_level - current_level`. Tidak boleh diisi manual.
4. **Level kompetensi memakai FK komposit** ke `competency_levels(competency_id, level)`, sehingga level
   yang tidak terdefinisi tidak dapat disimpan.
5. **Satu HCDP `berlaku` per tahun** ditegakkan partial unique index. Versi lama menjadi `digantikan`,
   bukan dihapus.
6. **`audit_events` dan `workflow_transitions` append-only** (trigger menolak UPDATE/DELETE).
7. **`evaluations` dan `attachments` polimorfik** — `subject_id`/`owner_id` tidak dapat memakai FK.
   Validitas tipe ditegakkan CHECK + action; jangan menambah tipe baru tanpa memperbarui CHECK.
8. **Tidak ada soft delete.** Riwayat dinonaktifkan lewat `status`/`active`, bukan dihapus.
9. **Waktu disimpan `timestamptz` (UTC)**; tampilan memakai `Asia/Jakarta`.
10. **`user_roles.organization_id`** memisahkan role tingkat OPD dari role lintas OPD. Unique memakai
    `NULLS NOT DISTINCT` agar penetapan role global tidak bisa diduplikasi.
11. **Nama tabel/kolom teknis berbeda dari ringkasan PRD §9, maksudnya sama**: `role_user` → `user_roles`,
    `sessions` → `user_sessions`, `idp.supervisor_id` → `supervisor_employee_id`,
    `knowledge_items.author_id` → `author_user_id`, `communities.coordinator_id` → `coordinator_user_id`,
    `evaluations.evidence` → `evidence_ref`. PRD memakai `gap` sebagai kolom; di sini `gap` adalah
    generated column. Semua entitas PRD ada di skema — tidak ada entitas yang hilang atau digabung.
12. **`competency_indicators.level` opsional** dan memakai FK komposit; `NULL` berarti indikator berlaku
    untuk semua level kompetensi tersebut.

### C.2 View pelaporan

| View | Isi |
|---|---|
| `v_employee_gap` | gap per pegawai × standar jabatan, memakai penilaian terbaru |
| `v_program_traceability` | jumlah kebutuhan HCDP/IDP per program + status |
| `v_idp_status` | ringkasan IDP per pegawai/tahun: jumlah item, item bergap, total gap |

View hanya untuk baca dan pelaporan. Jangan menulis ke view, jangan menambah logika otorisasi di view —
filter organisasi tetap di query aplikasi.

### C.3 Migrasi

| File | Isi |
|---|---|
| `0001_master_data.sql` | organizations, positions, employees, strategic goals, priority programs |
| `0002_competency.sql` | competencies, indicators, levels, job stds, employee competencies |
| `0003_identity_audit.sql` | roles, users, role_permissions, user_roles, sessions, audit, workflow rules/log, notifications, outbox, webhook, sync runs |
| `0004_planning.sql` | hcdp, hcdp_items, hcdp_targets, idp, idp_items, performance_dialogs |
| `0005_learning.sql` | programs, program_needs, curricula, classes, participants, activities, certifications |
| `0006_knowledge.sql` | evaluations, maturity, knowledge items, communities |
| `0007_attachments.sql` | attachments |
| `0008_triggers.sql` | fungsi dan trigger workflow/immutability/traceability/append-only |
| `0009_views_seed.sql` | 3 view + seed 10 role + 27 aturan transisi |

Aturan migrasi: setiap file idempoten hanya bila dijalankan sekali (migration runner mencatat versi).
Jangan mengedit migrasi yang sudah dirilis; buat file baru.

### C.4 Verifikasi yang sudah dijalankan

| Uji | Hasil |
|---|---|
| Eksekusi seluruh DDL di database kosong | 42 tabel + 3 view, `DDL OK` |
| `employee_type = 'politisi'` | ditolak CHECK |
| self-assessment dengan `validation_status = 'validated'` | ditolak CHECK |
| dua HCDP `berlaku` pada tahun sama | ditolak partial unique index |
| HCDP `berlaku` diubah tahunnya | ditolak trigger imutabilitas |
| amandemen: `berlaku → digantikan` tanpa `superseded_by_id` | ditolak trigger |
| transisi IDP `draft → berjalan` | ditolak trigger workflow |
| transisi sah `draft → … → selesai` | lolos, 6 baris `workflow_transitions` tercatat |
| program `diajukan` tanpa kompetensi/kebutuhan | ditolak trigger traceability |
| program `diajukan` dengan kebutuhan | lolos |
| UPDATE `audit_events` / DELETE `workflow_transitions` | ditolak trigger append-only |
| lampiran 26 MB | ditolak CHECK ukuran |
| dua user untuk satu pegawai | ditolak unique `users.employee_id` |

---

## Bagian D — State machine dan penegakannya

### D.1 Sumber kebenaran transisi

`workflow_rules(entity, from_status, to_status, permission)` adalah satu-satunya daftar transisi yang
sah. Trigger `enforce_workflow()` menolak transisi di luar daftar dan menulis `workflow_transitions`
secara otomatis.

| Entity | Transisi | Permission |
|---|---|---|
| `hcdp` | draft → diajukan | `hcdp.submit` |
| | diajukan → terverifikasi | `hcdp.verify` |
| | diajukan → draft | `hcdp.return` |
| | terverifikasi → final | `hcdp.consolidate` |
| | final → berlaku | `hcdp.approve` |
| | berlaku → digantikan | `hcdp.amend` |
| `idp` | draft → dinilai | `idp.self_assess` |
| | dinilai → direview | `idp.review` |
| | direview → disepakati | `idp.agree` |
| | direview → draft | `idp.return` |
| | disepakati → terverifikasi | `idp.verify` |
| | disepakati → draft | `idp.revise` |
| | terverifikasi → berjalan | `idp.approve` |
| | berjalan → selesai | `idp.close` |
| `learning_programs` | draft → diajukan → disetujui → berjalan → selesai | `program.*` |
| | draft/diajukan/disetujui → dibatalkan | `program.cancel` |
| `classes` | draft → dibuka → berjalan → selesai | `class.*` |
| | draft/dibuka → dibatalkan | `class.cancel` |

Database menegakkan **legalitas transisi**; aplikasi menegakkan **siapa yang boleh**. Dua lapisan ini
tidak boleh digabung: database tidak tahu user mana yang memanggil.

### D.2 Konteks aktor

Setiap action yang mengubah status wajib membuka transaksi dan menyetel konteks:

```sql
BEGIN;
SET LOCAL app.actor_user_id = '0199a4c2-…';
SET LOCAL app.transition_reason = 'Rapat Dewan Pengarah 9 Des 2026';
UPDATE hcdp SET status = 'berlaku', approved_by = $1, approved_at = now()
 WHERE id = $2 AND status = 'final';
COMMIT;
```

`workflow_transitions.actor_user_id` terisi dari konteks itu. Job sistem memakai
`app.actor_user_id` kosong dan wajib menulis `audit_events` dengan `actor_type='system'`.

### D.3 Prosedur amandemen HCDP

```
1. buat baris baru: year sama, version = lama.version + 1, supersedes_id = lama.id, status = draft
2. jalankan alur draft → diajukan → terverifikasi → final → berlaku (aktor berwenang)
3. dalam transaksi yang sama:
   UPDATE hcdp SET status='digantikan', superseded_by_id=<baru> WHERE id=<lama> AND status='berlaku'
4. partial unique index menjamin tidak pernah ada dua HCDP berlaku pada tahun yang sama
5. seluruh item/target versi baru disalin sebagai draft, bukan dipakai bersama
```

Langkah 3 dan 2 harus satu transaksi. Bila langkah 3 gagal, versi baru tidak boleh berlaku — jika tidak,
tahun tersebut punya dua dokumen aktif.

### D.4 Pemisahan tugas

| Aturan | Penegakan |
|---|---|
| Penyusun HCDP ≠ penyetuju | CHECK `hcdp_separation_of_duties` pada `consolidated_by` vs `approved_by` |
| Atasan tidak menyetujui IDP sendiri | policy: `users.employee_id <> idp.employee_id` saat `idp.approve`/`idp.review` |
| Verifikator CGS ≠ pemilik IDP | policy `idp.verify` |
| Role `dewan_pengarah` wajib untuk `hcdp.approve` | policy + seed role |

### D.5 Yang harus diuji ulang setiap perubahan trigger

1. Semua transisi sah lolos dan tercatat.
2. Semua transisi tidak sah ditolak dengan `check_violation`.
3. `berlaku` tidak dapat diubah selain menjadi `digantikan` dengan `superseded_by_id`.
4. Amandemen gagal total bila salah satu langkah gagal.
5. `audit_events` dan `workflow_transitions` tidak dapat diubah/dihapus.

---

## Bagian E — Login dan sesi (OAuth client HUB)

### E.1 Alur

```
1. GET /auth/login
   → buat state (32 byte) + code_verifier (43–128 char) + code_challenge S256
   → simpan dalam cookie terenkripsi `corpu_oauth` (HttpOnly, Secure, SameSite=Lax, 10 menit)
   → 302 HUB /api/v1/oauth/authorize?client_id=…&response_type=code
        &redirect_uri=https://corpu…/auth/callback&scope=…&state=…&code_challenge=…

2. HUB → SIM-ASN → HUB /auth/callback → 302 Corpu /auth/callback?code=…&state=…

3. GET /auth/callback
   → bandingkan state dengan cookie; tidak cocok/hilang → 400, hapus cookie
   → POST HUB /api/v1/oauth/token {client_id, client_secret, code, redirect_uri, code_verifier}
   → GET HUB /api/v1/users/me (Bearer token identitas)
   → upsert users berdasarkan hub_user_id
   → buat baris user_sessions, set cookie `corpu_session`
   → hapus cookie `corpu_oauth`, token identitas dibuang dari memori
   → 303 ke halaman awal atau `redirect_to` yang tersimpan
```

### E.2 Cookie pra-login

Cookie `corpu_oauth` berisi `{state, code_verifier, redirect_to, exp}` dan dienkripsi dengan
`crypt::Encrypter`. Tidak ada tabel tambahan dan tidak ada state di URL selain yang dikirim ke HUB.
Cookie berumur 10 menit, sekali pakai, dan dihapus pada callback (sukses maupun gagal).

### E.3 Sesi

| Aspek | Aturan |
|---|---|
| Nilai cookie `corpu_session` | 32 byte acak (base64url), tidak pernah disimpan di database |
| Yang disimpan | `sha256(cookie)` di `user_sessions.token_hash` |
| Atribut cookie | `HttpOnly; Secure; SameSite=Lax; Path=/` |
| Umur | 8 jam kerja, diperpanjang saat aktif; `expires_at` di database |
| Rotasi | id sesi baru setiap login dan setiap kenaikan hak akses |
| Logout | hapus baris sesi + cookie; panggil HUB `/auth/logout` best-effort |
| CSRF | token per sesi, header `X-CSRF` untuk semua non-GET; token tidak di cookie |
| Suspensi | `users.status='suspended'` → sesi ditolak pada request berikutnya |

### E.4 Penanganan kegagalan

| Kondisi | Perilaku |
|---|---|
| SIM-ASN/HUB mati saat login | halaman 503 dengan pesan "Layanan login sedang tidak tersedia"; sesi berjalan tetap sah |
| `state` tidak cocok | 400, audit `auth.state_mismatch`, tidak membuat sesi |
| `code_verifier` salah | 400, audit `auth.pkce_failed` |
| Akun belum punya role | login sukses, tampil halaman "Akun belum memiliki akses" |
| `employee_external_id` null | login sukses, akun ditandai "belum tertaut"; admin menautkan lewat pencarian NIP |
| Akun suspended | 403, sesi lama langsung tidak berlaku |

### E.5 Larangan

1. Jangan pernah mengirim access/refresh token HUB ke browser.
2. Jangan menyimpan token identitas setelah profil diambil.
3. Jangan membuat formulir password, termasuk "login darurat".
4. Jangan mengambil role dari HUB; `users/me` hanya identitas.
5. Jangan memakai email sebagai kunci; kunci adalah `hub_user_id`.

### E.6 Konfigurasi bootstrap

Hanya tiga nilai di `.env`/secret manager:

```
HUB_BASE_URL=https://hub.bkpsdm.karawangkab.go.id
HUB_CLIENT_ID=corpu
HUB_CLIENT_SECRET=…
```

Ketiganya identitas mesin Corpu ke platform sendiri, bukan kredensial sistem eksternal. Kredensial S3
infra juga boleh di `.env` (lihat Bagian J). Tidak ada endpoint atau token integrasi lain di `.env`.

---

## Bagian F — RBAC

### F.1 Penamaan permission

Format `domain.aksi` atau `domain.subjek.aksi`. Permission disimpan di `role_permissions`, dicek oleh
middleware `require_permission`, dan dipetakan ke policy untuk aturan berbasis data (pemilik, OPD,
atasan).

| Domain | Permission |
|---|---|
| HCDP | `hcdp.submit`, `hcdp.verify`, `hcdp.consolidate`, `hcdp.approve`, `hcdp.return`, `hcdp.amend` |
| IDP | `idp.self_assess`, `idp.review`, `idp.agree`, `idp.return`, `idp.verify`, `idp.revise`, `idp.approve`, `idp.close` |
| Kompetensi | `competency.write`, `competency.assess`, `competency.validate` |
| Program | `program.submit`, `program.approve`, `program.start`, `program.finish`, `program.cancel` |
| Kelas | `class.open`, `class.start`, `class.finish`, `class.cancel`, `participant.manage`, `certificate.issue` |
| Aktivitas | `activity.write`, `activity.validate` |
| Pengetahuan | `knowledge.write`, `knowledge.curate` |
| Evaluasi | `evaluation.write`, `maturity.write` |
| Administrasi | `admin.users`, `admin.roles`, `admin.masterdata`, `audit.read`, `report.read` |

### F.2 Matriks role

| Role | Permission |
|---|---|
| `admin_sistem` | `admin.users`, `admin.roles`, `admin.masterdata`, `audit.read`, `report.read` |
| `dewan_pengarah` | `hcdp.approve`, `report.read` |
| `clo` | `hcdp.verify`, `hcdp.consolidate`, `hcdp.amend`, `hcdp.return`, `program.approve`, `evaluation.write`, `maturity.write`, `report.read` |
| `cgs` | `hcdp.verify`, `hcdp.return`, `idp.verify`, `competency.write`, `competency.validate`, `report.read` |
| `kelompok_keahlian` | `competency.write`, `competency.assess`, `knowledge.curate`, `evaluation.write` |
| `kepala_opd` | `hcdp.submit`, `idp.review`, `idp.return`, `idp.approve`, `program.submit`, `report.read` |
| `pengelola_opd` | `hcdp.submit`, `idp.verify`, `program.submit`, `class.open`, `participant.manage`, `report.read` |
| `atasan` | `idp.review`, `idp.agree`, `idp.return`, `activity.validate` |
| `pegawai` | `idp.self_assess`, `idp.revise`, `activity.write`, `knowledge.write` |
| `pengelola_pembelajaran` | `program.submit`, `program.start`, `class.open`, `class.start`, `class.finish`, `participant.manage`, `certificate.issue`, `evaluation.write` |

Satu pengguna boleh punya beberapa role. Role `dewan_pengarah` tidak otomatis bisa menyusun HCDP;
`clo` tidak otomatis bisa menetapkan; pemisahan ini disengaja.

### F.3 Scope organisasi

`user_roles.organization_id` menentukan batas data:

1. Role dengan `organization_id` hanya berlaku untuk OPD itu dan turunannya.
2. `enforce_org_scope` menambahkan filter `organization_id IN (scope)` pada query daftar.
3. Akses ke ID di luar scope → **404**, bukan 403.
4. Role lintas OPD (`organization_id IS NULL`) hanya untuk `admin_sistem`, `clo`, `cgs`, `dewan_pengarah`.

### F.4 Uji kebijakan wajib

| Kasus | Harapan |
|---|---|
| Atasan menyetujui IDP sendiri | 403 |
| Kepala OPD mengakses IDP pegawai OPD lain | 404 |
| CLO menetapkan HCDP | 403 (hanya `dewan_pengarah`) |
| Penyusun HCDP menjadi penyetuju | ditolak CHECK database |
| Pegawai mengubah standar kompetensi jabatan | 403 |
| Admin sistem melihat audit | 200, tetapi tidak dapat mengubah |

---

## Bagian G — Klien HUB

### G.1 Token aplikasi

```
POST {HUB_BASE_URL}/api/v1/apps/token
{ "grant_type": "client_credentials", "client_id": HUB_CLIENT_ID, "client_secret": HUB_CLIENT_SECRET }
```

| Aspek | Aturan |
|---|---|
| Penyimpanan | cache in-memory per worker; **tidak** di database, file, atau log |
| Umur | `expires_in` 3600 detik; refresh 60 detik sebelum kedaluwarsa |
| 401 dari HUB | buang token, minta sekali lagi, ulangi request satu kali |
| Gagal minta token | job gagal dengan backoff; halaman baca memakai data lokal |
| Multi-worker | setiap worker memegang token sendiri; tidak ada rate limit SIM-ASN |

### G.2 Endpoint yang dipakai

| Kebutuhan | Endpoint HUB | Token |
|---|---|---|
| Token mesin | `POST /api/v1/apps/token` | – |
| Daftar pegawai | `GET /api/v1/resources/employees?employee_type=pns,pppk,pppk_pw&page=N&per_page=100` | app |
| Satu pegawai | `GET /api/v1/resources/employees/{external_id}` | app |
| Organisasi | `GET /api/v1/resources/organizations` | app |
| Jabatan | `GET /api/v1/resources/positions` | app |
| Status job | `GET /api/v1/sync-jobs/{id}` | app |
| Login pengguna | `GET /oauth/authorize`, `POST /oauth/token`, `GET /users/me` | identitas |

Corpu **tidak** memakai `/integrations/*` dan tidak mengubah integrasi platform.

### G.3 Paginasi

```
page = 1
loop:
  response = GET resource?page=page&per_page=100&employee_type=…
  validasi: response.meta.per_page <= 100
  simpan/upsert response.data
  if response.meta.current_page >= response.meta.last_page: break
  page += 1
  if page > 10_000: hentikan dengan error (proteksi loop)
setelah selesai:
  if applied_count jauh di bawah meta.total: tandai partial dan jalankan rekonsiliasi
```

Jangan memakai `while data.len() == per_page` sebagai kondisi berhenti — halaman terakhir bisa penuh.
Kondisi berhenti adalah `current_page == last_page`.

### G.4 Retry dan timeout

| Kondisi | Perilaku |
|---|---|
| Timeout koneksi | 15 detik; retry 1s, 5s, 30s; maksimal 3 kali |
| 5xx | retry dengan backoff yang sama |
| 429 | hormati `Retry-After` bila ada; tidak ada rate limit saat ini, tetap defensif |
| 4xx lain | gagal cepat, jangan retry |
| 401 | refresh token sekali, lalu ulangi sekali |
| Body bukan JSON valid | gagal, catat potongan body yang sudah diredaksi |

### G.5 Data stale

1. `meta.stale: true` → data tetap dipakai, `employees.synced_at` tidak diperbarui.
2. UI menampilkan banner "Data per {tanggal}, sinkronisasi terakhir gagal".
3. Operasi tulis yang membutuhkan data segar (mis. verifikasi IDP) boleh menampilkan peringatan, tetapi
   tidak boleh gagal total hanya karena HUB mati.
4. Tidak ada fallback ke SIM-ASN langsung.

### G.6 Webhook masuk

| Aspek | Aturan |
|---|---|
| Endpoint | `POST /api/webhook/hub` |
| Auth | `X-Hub-Signature-256: sha256=<hmac(raw_body, secret)>` + `X-Hub-Timestamp` |
| Secret | per subscription, disimpan terenkripsi di `webhook_endpoints.secret_encrypted` |
| Replay | tolak timestamp lebih dari 5 menit; `event_id` unik di `webhook_events` |
| Idempotensi | `INSERT … ON CONFLICT (event_id) DO NOTHING`; duplikat → `200` tanpa proses ulang |
| Respons | `200` cepat; pemrosesan di job `process_webhook_event` |
| Gagal proses | `error` terisi, bukan dihapus; retry manual dari console |

Event yang dipakai: `sync.completed`, `sync.failed`, `credential.expiring`, `integration.updated`.
`integration.updated` memicu refresh cache referensi, bukan mengubah data bisnis.

---

## Bagian H — Sinkronisasi master data

### H.1 Urutan

```
1. organizations  (struktur OPD)
2. positions      (jabatan; butuh organizations)
3. employees      (butuh positions + organizations)
```

Sinkronisasi pegawai tidak boleh berjalan bersamaan dengan dirinya sendiri. Kunci: satu advisory lock
PostgreSQL per resource (`pg_try_advisory_lock(hashtext('sync:employees'))`).

### H.2 Kunci upsert

| Tabel | Kunci | Catatan |
|---|---|---|
| `organizations` | `external_id` | `parent_id` diisi setelah seluruh halaman terbaca |
| `positions` | `external_id` | `organization_id` boleh null |
| `employees` | `external_id` | **bukan** NIP |

`employee_number` diperbarui bila berubah, tetapi tidak pernah menjadi kunci. Bila `nip` null, nilai lama
tidak dihapus otomatis — tulis `employee_number = NULL` hanya bila sumber memang mengirim null dan
`source_updated_at` lebih baru.

### H.3 Filter wajib

1. Setiap tarikan mengirim `employee_type=pns,pppk,pppk_pw`.
2. Bila HUB tidak mendukung filter (regresi), Corpu memfilter di sisi klien **dan** mencatat anomali;
   CHECK database tetap menolak `politisi`.
3. Jumlah `applied_count` tidak boleh melebihi `meta.total`; selisih > 5% → job `partial`.

### H.4 Null dan bentuk aneh

| Kasus SIM-ASN | Perlakuan |
|---|---|
| `nip: null` | `employee_number = NULL`, UI menampilkan "—" |
| `skpd: null` | `organization_id = NULL`, UI "Belum terhubung ke OPD" |
| `unit_kerja: null` | `position_id = NULL`, UI "Jabatan belum tersedia" |
| `tanggal_pensiun` null/objek | disimpan sebagai `source_updated_at` konteks saja; tidak dipakai untuk status |
| `custom_fields` null/array | diabaikan; tidak masuk skema inti |
| `skpd.id` integer, `skpd.nama` text | kedua bentuk dipetakan ke `organizations.external_id`/`name` |

Jangan membuat asumsi bahwa setiap pegawai punya OPD, jabatan, atau NIP.

### H.5 Volume dan jadwal

- 20.247 pegawai, `per_page=100` → ±203 halaman per siklus penuh.
- Sinkronisasi penuh harian di luar jam kerja; sinkronisasi inkremental bila HUB menyediakan filter
  `updated_since`.
- Target: 1 worker menyelesaikan penuh < 15 menit; bila lebih, tambah worker per halaman dengan
  `hub_sync_runs` sebagai koordinasi.
- Jangan menahan satu transaksi untuk 203 halaman. Commit per halaman (atau per 5 halaman).

---

## Bagian I — Integritas perencanaan

### I.1 HCDP

1. `hcdp` + `hcdp_items` + `hcdp_targets` disimpan sebagai versi; tidak ada kolom target tetap.
2. `berlaku` immutable di tingkat database. Amandemen mengikuti Bagian D.3.
3. Satu tahun hanya punya satu `berlaku`; partial unique index adalah pengaman terakhir.
4. Item tanpa `rationale` tidak dapat disimpan (`NOT NULL`), memaksa jejak alasan.
5. `hcdp_targets.target_level` memakai FK komposit ke level kompetensi yang sah.

### I.2 IDP

1. Kunci versi: `(employee_id, period_year, version)`. Revisi membuat versi baru; versi lama tidak
   dihapus, statusnya tetap tercatat.
2. `gap` dihitung database. Aplikasi tidak boleh menulis gap.
3. Atasan langsung disimpan sebagai `supervisor_employee_id`, bukan user id, agar tetap valid saat
   pengguna berganti jabatan.
4. `idp_supervisor_not_self` menolak atasan = pegawai.
5. Verifikasi dan persetujuan menyimpan user + waktu; alasan penolakan masuk `workflow_transitions.reason`.
6. IDP harus berfungsi tanpa LMS. Menonaktifkan modul learning tidak boleh memutus IDP.

### I.3 Self-assessment vs tervalidasi

Database menolak `source='self' AND validation_status='validated'`. Turunannya:

| Sumber | Boleh `validated` | Ditampilkan sebagai |
|---|---|---|
| `self` | tidak | "Penilaian mandiri" (selalu) |
| `atasan` | ya | "Penilaian atasan" |
| `asesmen` | ya | "Hasil asesmen" |
| `sertifikat` | ya | "Sertifikat" |
| `rpl` | ya | "RPL" |

UI wajib membedakan secara visual; jangan pernah menampilkan nilai self-assessment sebagai setara
asesmen.

### I.4 Rantai penelusuran program

Trigger menolak `diajukan`/`disetujui`/`berjalan`/`selesai` bila:

1. `competency_id` null, atau
2. tidak ada baris `program_needs`.

Alur perbaikan di UI: tampilkan daftar kebutuhan yang belum terhubung + tombol "Tautkan HCDP/IDP".
Jangan menampilkan error database mentah.

### I.5 Konkurensi

1. Formulir memuat `updated_at`; simpan mengirim `If-Match` (nilai `updated_at`). Konflik → `409` dengan
   pesan "data telah berubah, muat ulang".
2. Unique index menangkap duplikasi (HCDP tahun/versi, item per kompetensi, peserta per kelas).
3. Aksi transisi memakai `UPDATE … WHERE id = $1 AND status = $2`; nol baris = konflik, bukan sukses.

---

## Bagian J — Berkas dan object storage

### J.1 Konfigurasi

| Nilai | Lokasi | Keterangan |
|---|---|---|
| `S3_ENDPOINT`, `S3_REGION`, `S3_BUCKET` | `.env`/config | infrastruktur, bukan integrasi bisnis |
| `S3_ACCESS_KEY`, `S3_SECRET_KEY` | secret manager | kredensial infrastruktur |
| Presign TTL | config | 5 menit untuk GET, 10 menit untuk PUT |

Tidak ada endpoint HUB untuk berkas. Tidak ada `storage_*` di Corpu.

### J.2 Unggah

```
1. klien minta presigned PUT ke action (cek permission + owner_type)
2. server memvalidasi nama, MIME allowlist, ukuran <= 25 MB
3. klien PUT langsung ke object storage
4. klien melapor selesai; server HEAD objek (ukuran + checksum) sebelum menulis `attachments`
5. objek tanpa baris `attachments` adalah orphan; dibersihkan job mingguan
```

MIME allowlist: `application/pdf`, `image/jpeg`, `image/png`, `application/vnd.openxmlformats-*`,
`text/plain`. Jangan memercayai `Content-Type` dari klien; verifikasi signature file bila memungkinkan.

### J.3 Akses

Presigned GET hanya dibuat setelah policy memeriksa:

1. pengguna punya permission melihat pemilik berkas (IDP, program, sertifikat, artikel), dan
2. berkas berada dalam scope organisasi pengguna (bila relevan).

URL tidak boleh permanen dan tidak boleh diindeks.

### J.4 Retensi

Menghapus catatan bisnis tidak menghapus berkas otomatis. Arsipkan objek, jangan hapus, sampai kebijakan
retensi ditetapkan (O-05 di `00`). Metadata `attachments` tetap ada meski objek dipindahkan ke storage
arsip.

---

## Bagian K — Layar dan komponen UI

### K.1 Peta route

| Route | Halaman | Permission |
|---|---|---|
| `/` | Dashboard sesuai role | sesi |
| `/kompetensi` | Daftar kompetensi | `competency.write` atau baca |
| `/kompetensi/{id}` | Detail + level + indikator | baca |
| `/standar-jabatan` | Standar per jabatan | `competency.write` |
| `/profil-saya` | Profil kompetensi + self-assessment | `idp.self_assess` |
| `/hcdp` | Daftar HCDP per tahun | `hcdp.submit`/baca |
| `/hcdp/{id}` | Editor HCDP + item + target | `hcdp.submit` |
| `/hcdp/{id}/verifikasi` | Antrean verifikasi CGS | `hcdp.verify` |
| `/hcdp/{id}/konsolidasi` | Konsolidasi CLO | `hcdp.consolidate` |
| `/idp` | IDP saya / bawahan / OPD | sesuai role |
| `/idp/{id}` | Editor IDP + gap + dialog | `idp.*` |
| `/program` | Katalog program | baca |
| `/program/{id}/penelusuran` | Rantai kebutuhan | `program.submit` |
| `/kelas/{id}` | Kelas, peserta, penilaian | `participant.manage` |
| `/pengetahuan` | Repository | baca |
| `/pengetahuan/{slug}` | Artikel | baca |
| `/evaluasi` | Evaluasi program & maturitas | `evaluation.write` |
| `/laporan` | Laporan & ekspor | `report.read` |
| `/administrasi/pengguna` | Pengguna & role | `admin.users` |
| `/administrasi/audit` | Audit trail | `audit.read` |

### K.2 Struktur halaman Inertia

Setiap halaman menerima shared props dari `bkpsdm-ui-kit`: `UiKitSharedProps`, `FlashBag`, `ThemePref`.
Jangan menduplikasi flash message atau tema di props lokal.

```
resources/js/pages/
├── dashboard/{kabupaten,opd,saya}.svelte
├── competency/{index,detail,standards}.svelte
├── planning/{hcdp-list,hcdp-editor,hcdp-verify,hcdp-consolidate,idp-list,idp-editor}.svelte
├── learning/{programs,program-trace,classes,class-detail}.svelte
├── knowledge/{index,article,editor}.svelte
├── evaluation/{programs,maturity}.svelte
├── admin/{users,roles,audit,masterdata}.svelte
└── auth/{login-error,no-access}.svelte
```

### K.3 Komponen

| Kebutuhan | Komponen |
|---|---|
| Tabel daftar | **`BkDataTable`** (belum ada wrapper Svelte — bangun sekali) |
| Pohon organisasi/kompetensi | **`BkTree`** |
| Tanggal periode | **`BkDatePicker`** |
| Pencarian NIP/nama | **`BkSearchbar`** |
| Unggah bukti | **`BkFileUpload`** |
| Status workflow | `BkBadge` + `BkTimeline` (bila tersedia) |
| Formulir | `BkForm`, `BkInput`, `BkSelect`, `BkTextarea` |
| Dialog konfirmasi | `BkModal` |

Lima komponen bertanda tebal dibangun **sekali** di `resources/js/components/bk/` sebagai wrapper tipis
di atas kelas `bk-*`, lalu dipakai seluruh aplikasi. Jangan membuat tabel/tree/picker ad-hoc per halaman.

### K.4 Bahasa dan format

1. Seluruh teks UI berbahasa Indonesia; istilah teknis tetap Inggris bila lazim.
2. Tanggal `id-ID`, zona `Asia/Jakarta`, format `9 Des 2026`.
3. Angka memakai pemisah ribuan Indonesia.
4. Label status workflow memakai istilah PRD (`diajukan`, `terverifikasi`, `berlaku`, `digantikan`).
5. NIP kosong tampil "—", bukan string kosong atau `null`.

### K.5 Keadaan kosong dan galat

| Keadaan | Tampilan |
|---|---|
| Pegawai tanpa OPD/jabatan | "Belum terhubung ke OPD" + petunjuk admin |
| Data HUB stale | banner waktu sinkronisasi terakhir, bukan error |
| HUB tidak tersedia | data lokal + banner "mode terbatas" |
| Program tanpa kebutuhan | panel "Rantai penelusuran belum lengkap" + aksi |
| Tidak punya role | halaman "Akun belum memiliki akses" |
| 404 karena scope | halaman tidak ditemukan standar (jangan bocorkan keberadaan) |

---

## Bagian L — Audit, notifikasi, pelaporan

### L.1 Aksi yang wajib diaudit

`auth.login`, `auth.logout`, `auth.state_mismatch`, `auth.pkce_failed`,
`user.role_granted`, `user.role_revoked`,
`employee.linked`, `masterdata.synced`,
`hcdp.submitted`, `hcdp.verified`, `hcdp.consolidated`, `hcdp.approved`, `hcdp.amended`,
`idp.submitted`, `idp.reviewed`, `idp.agreed`, `idp.verified`, `idp.approved`, `idp.revised`,
`program.submitted`, `program.approved`, `class.graded`, `certificate.issued`,
`knowledge.published`, `evaluation.recorded`,
`attachment.uploaded`, `attachment.accessed`.

### L.2 Bentuk audit

```json
{
  "actor_user_id": "…",
  "actor_type": "user",
  "action": "hcdp.approved",
  "target_type": "hcdp",
  "target_id": "…",
  "changes": { "status": { "from": "final", "to": "berlaku" } },
  "correlation_id": "…"
}
```

`changes` tidak boleh memuat token, password, isi berkas, atau data pribadi yang tidak perlu. Redaksi
diterapkan sebelum insert, bukan saat menampilkan.

### L.3 Notifikasi

| Pemicu | Penerima |
|---|---|
| HCDP diajukan | verifikator CGS |
| HCDP dikembalikan | penyusun OPD |
| HCDP berlaku | kepala OPD + CLO |
| IDP direview/disepakati/terverifikasi | pegawai + atasan |
| Sertifikat terbit | pegawai |
| Kredensial HUB mendekati kedaluwarsa | admin sistem (dari webhook) |
| Sinkronisasi gagal 2x berturut | admin sistem |

Notifikasi disimpan di `notifications` dan dikirim lewat `outbox_events` (email/in-app). Jangan mengirim
email langsung dari handler.

### L.4 Pelaporan

1. Laporan memakai view `v_*` + filter organisasi.
2. Ekspor besar (20 ribu pegawai) dibuat sebagai job, hasilnya berkas di object storage, tautan
   presigned 15 menit.
3. Angka "realisasi" menunggu definisi resmi (O-05 di `00`). Jangan menamai kolom `realisasi` sebelum
   definisinya ditetapkan; pakai `actual_count` bila perlu.

---

## Bagian M — Strategi pengujian

### M.1 Lapisan

| Lapisan | Isi |
|---|---|
| Unit | aturan RBAC, perhitungan gap, validasi form, signature webhook |
| Integrasi DB | trigger, constraint, transisi, unique index (PostgreSQL nyata, bukan mock) |
| Kontrak HUB | fixture respons nyata; pagination 203 halaman; 401/5xx/timeout |
| E2E | login (mock HUB), HCDP sampai berlaku, IDP sampai berjalan, program sampai disetujui |

### M.2 Uji database wajib

Seluruh baris di Bagian C.4 dijalankan otomatis di CI. Tambahan:

1. Amandemen HCDP dengan `superseded_by_id` yang menunjuk versi lain ditolak (validasi aplikasi).
2. `workflow_rules` yang dihapus membuat transisi terkait gagal — uji bahwa seed lengkap.
3. Insert `program_needs` dengan `source_type` tidak dikenal ditolak.
4. `attachments` dengan `storage_key` ganda ditolak.
5. `maturity_assessments` dengan skor 0 atau 6 ditolak.

### M.3 Fixture SIM-ASN

Gunakan respons tersanitasi (tanpa NIP asli) yang memuat:

1. `nip: null` (jenis politisi) → tidak boleh masuk `employees`.
2. `skpd: null`, `unit_kerja: null` → pegawai tetap tersimpan.
3. `tanggal_pensiun` null dan objek → keduanya tidak memecahkan parser.
4. `custom_fields` null dan array → diabaikan.
5. Paginator `per_page=3`, `total=20247`, `last_page=6749` → loop berhenti tepat.

### M.4 Uji login

| Kasus | Harapan |
|---|---|
| state tidak cocok | 400, tidak ada sesi |
| PKCE verifier salah | 400 |
| code dipakai dua kali | 400 pada percobaan kedua |
| HUB mengembalikan identitas tanpa `employee_external_id` | sesi dibuat, akun "belum tertaut" |
| user suspended | 403 |
| cookie sesi dicuri lalu dipakai setelah logout | 401 (baris sesi dihapus) |

### M.5 Target performa

| Operasi | Target |
|---|---|
| Daftar 20 ribu pegawai (halaman 50 baris) | p95 < 800 ms |
| Simpan formulir IDP | p95 < 1,2 s |
| Sinkronisasi penuh | < 15 menit, commit per halaman |
| Presign berkas 25 MB | < 300 ms (tanpa transfer) |

---

## Bagian N — Rencana kerja

| ID | Pekerjaan | Bergantung | Selesai bila |
|---|---|---|---|
| T01 | Bootstrap crate, config, migrasi SQL, CI | – | `cargo test` + migrasi di DB kosong hijau |
| T02 | Layout Inertia + UI Kit + 5 komponen hilang | T01 | halaman contoh memakai token `--bk-*` |
| T03 | Skema + trigger + seed workflow | T01 | 13 uji database Bagian C.4 hijau |
| T04 | Login OAuth HUB + sesi + CSRF | T03 | 6 uji login Bagian M.4 hijau |
| T05 | RBAC + scope OPD + policy | T03, T04 | matriks F.2 dan uji F.4 hijau |
| T06 | Klien HUB + token cache + paginasi | T01 | fixture 203 halaman, retry, 401 |
| T07 | Sinkronisasi employees/organizations/positions | T06 | 20.247 fixture tersimpan, `politisi` ditolak |
| T08 | Halaman admin: pengguna, role, tautkan akun | T04, T05 | admin dapat menautkan akun tanpa employee |
| T09 | Audit + notifikasi + outbox | T03 | setiap aksi L.1 tercatat |
| T10 | Master kompetensi + level + indikator | T03 | CRUD + FK komposit diuji |
| T11 | Standar kompetensi jabatan | T10, T07 | versi standar + efektif |
| T12 | Self-assessment + profil + pembeda sumber | T11 | self tidak bisa tervalidasi di UI/DB |
| T13 | HCDP: editor, item, target | T10, T11 | transisi D.1 lengkap |
| T14 | HCDP: verifikasi, konsolidasi, penetapan, amandemen | T13 | amandemen D.3 diuji |
| T15 | IDP: editor, gap, dialog kinerja | T12 | gap generated, versi lama tersimpan |
| T16 | IDP: review, verifikasi, approval, penutupan | T15 | SoD atasan sendiri ditolak |
| T17 | Program + rantai penelusuran | T13, T15 | trigger traceability diuji |
| T18 | Kelas, peserta, penilaian, sertifikat | T17 | nilai 0–100, sertifikat + RPL |
| T19 | Aktivitas experiential/social + validasi bukti | T18 | aktivitas tanpa LMS tercatat |
| T20 | Evaluasi program + maturitas 7 elemen | T18 | skor 1–5, bukti wajib |
| T21 | Pengetahuan + komunitas | T05 | kurasi, kedaluwarsa, tidak dihapus |
| T22 | Laporan + ekspor + dasbor | T07…T20 | 3 view + filter scope |

### Pemetaan ke fase PRD

| Fase PRD | Pekerjaan |
|---|---|
| 1 — Fondasi | T01–T12 |
| 2 — HCDP | T13–T14, T17 (bagian hcdp) |
| 3 — IDP + LMS | T15–T19 |
| 4 — Evaluasi, pengetahuan, pelaporan | T20–T22 |

Fase 1 bergantung pada HUB Fase 3 (adapter SIM-ASN). Selama HUB belum siap, T06/T07 memakai fixture;
jangan menambahkan pemanggilan langsung ke SIM-ASN sebagai jalan pintas.

---

## Bagian O — Risiko dan aturan wajib

### O.1 Risiko teknis

| Risiko | Dampak | Mitigasi |
|---|---|---|
| HUB belum siap saat Fase 1 | master data kosong | fixture + mode terbatas; jangan hardcode data |
| 20.247 record via 203 halaman | sinkronisasi awal lambat | commit per halaman, ukur, jadwalkan malam |
| `employee_external_id` tidak dikirim HUB | akun tidak otomatis tertaut | login tetap jalan + penautan admin |
| Standar kompetensi belum ditetapkan (O-02) | IDP tidak punya target sah | mulai dari kompetensi generik; tandai TODO(O-02) |
| Trigger workflow salah seed | semua transisi gagal | uji seed + uji transisi di CI |
| Amandemen tidak atomik | dua HCDP berlaku | satu transaksi + partial unique index |
| Politisi lolos lewat jalur lain | data kotor | CHECK database + filter HUB + uji fixture |
| Object storage belum tersedia | bukti tidak dapat diunggah | buffer metadata, fitur unggah nonaktif dengan pesan jelas |

### O.2 Aturan wajib untuk AI coding agent

1. Jangan memanggil SIM-ASN, SOTK, TALENTA, SSO Pemkab, atau sistem eksternal mana pun. Hanya HUB.
2. Jangan menyimpan URL/token/kredensial integrasi di source atau `.env` selain bootstrap E.6/J.1.
3. Jangan membuat formulir password atau login lokal.
4. Jangan memakai NIP/email sebagai kunci; kunci pegawai `external_id`, kunci login `hub_user_id`.
5. Jangan menandai `employee_number`, `organization_id`, `position_id` sebagai wajib.
6. Jangan menyimpan `politisi`; `employee_type` dibatasi CHECK.
7. Jangan menulis `gap`; biarkan generated column.
8. Jangan mengubah baris `hcdp` berstatus `berlaku`; buat amandemen.
9. Jangan melewati `workflow_rules`; setiap transisi lewat action + konteks aktor.
10. Jangan menghapus `audit_events`, `workflow_transitions`, atau histori IDP/HCDP.
11. Jangan menaruh byte berkas di database; hanya metadata + object storage.
12. Jangan membuat modul penyimpanan berkas yang memanggil HUB.
13. Jangan memakai hex atau kelas Tailwind langsung; hanya token dan komponen UI Kit.
14. Jangan menampilkan self-assessment seolah asesmen tervalidasi.
15. Jangan mengisi item terbuka O-02/O-03/O-05 dengan asumsi; buat `TODO(O-xx)`.
16. Jangan menambah kolom/tabel tanpa migrasi baru dan tanpa memperbarui dokumen ini.
17. Jangan commit `Cargo.lock` yang menunjuk versi `laravel-rust` selain 0.3.0 tanpa keputusan.
18. Setiap endpoint/aksi baru wajib punya uji otorisasi, termasuk kasus scope → 404.

---

## Bagian P — Item terbuka yang memblokir

| ID (00) | Pertanyaan | Memblokir | Perilaku sementara |
|---|---|---|---|
| O-02 | Standar & level kompetensi resmi | T10/T11/T12 | struktur siap; isi menunggu; `TODO(O-02)` |
| O-03 | Batas akses IDP: atasan melihat semua bawahan? | T16 | default: hanya bawahan langsung |
| O-05 | Definisi "realisasi" & target indikator | T20/T22 | gunakan `actual_count`, jangan klaim realisasi |
| O-05 (HUB) | Retensi log integrasi & data pribadi | T09/J.4 | simpan, jangan hapus; tandai TODO |

Selain itu, satu ketergantungan eksternal yang perlu dikonfirmasi saat integrasi: apakah HUB mengirim
`employee_external_id` di `users/me`. Rancangan sudah menangani `null`; tidak memblokir coding.

---

## Lampiran — Ringkasan keputusan dokumen ini

| # | Keputusan | Alasan |
|---|---|---|
| K-01 | `uuidv7()` untuk seluruh id | urut waktu, indeks ramah, bawaan PostgreSQL 18 |
| K-02 | `employees.employee_type` dibatasi CHECK | pertahanan terakhir terhadap data non-ASN |
| K-03 | `gap` generated column | tidak mungkin drift dari current/target |
| K-04 | Level kompetensi FK komposit | level tak terdefinisi tidak dapat disimpan |
| K-05 | `workflow_rules` + trigger | state machine PRD ditegakkan database |
| K-06 | `workflow_transitions` append-only | riwayat audit tidak dapat dihapus |
| K-07 | HCDP `berlaku` immutable + partial unique | amandemen tidak pernah menghasilkan dua dokumen aktif |
| K-08 | Traceability program lewat trigger | aturan PRD tidak bergantung disiplin kode |
| K-09 | Token identitas tidak disimpan | mengurangi permukaan kebocoran |
| K-10 | App token HUB di cache memori | tidak ada rahasia integrasi di database Corpu |
| K-11 | Webhook HMAC + `event_id` unik | aman dari replay dan duplikasi |
| K-12 | Berkas metadata di DB, byte di S3 | sesuai ADR-011 dan batas 25 MB |
| K-13 | 5 komponen UI Kit dibangun sekali | mencegah tabel/form ad-hoc |
| K-14 | Satu transaksi untuk amandemen | integritas HCDP tahunan |
