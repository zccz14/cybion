-- Schema 69 renames the search override to the search model it names.
CREATE TABLE api_keys (
  id TEXT PRIMARY KEY,
  label TEXT NOT NULL,
  prefix TEXT NOT NULL,
  secret_hash TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL,
  last_used_at INTEGER,
  revoked_at INTEGER
);
CREATE TABLE exe_identity (
  id INTEGER PRIMARY KEY CHECK(id=1),
  secret TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE history_records (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  kind TEXT NOT NULL DEFAULT 'input' CHECK(kind IN ('input','response_output','tool_output','checkpoint','activity')),
  payload TEXT NOT NULL DEFAULT '{}',
  created_at INTEGER NOT NULL
, worker_owner_user_id TEXT, worker_grant_id TEXT, worker_call_id TEXT, worker_input_id INTEGER, worker_output_phase TEXT, worker_screenshot INTEGER NOT NULL DEFAULT 0);
CREATE TABLE integration_settings (
  id INTEGER PRIMARY KEY CHECK(id=1),
  openai_consumer_id TEXT NOT NULL DEFAULT '',
  openai_consumer_secret TEXT NOT NULL DEFAULT '',
  openai_base_url TEXT NOT NULL DEFAULT 'https://openai.ntnl.io/v1',
  linkit_bot_id TEXT NOT NULL DEFAULT '',
  linkit_bot_token TEXT NOT NULL DEFAULT '',
  linkit_username TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL
, api_key TEXT NOT NULL DEFAULT '', linkit_language TEXT NOT NULL DEFAULT '');
CREATE TABLE machines (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  command TEXT NOT NULL,
  interval_seconds INTEGER NOT NULL,
  thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
  last_run_at INTEGER,
  last_exit INTEGER,
  offline_notified_at INTEGER,
  created_at INTEGER NOT NULL
, intent TEXT);
CREATE TABLE "manuals" (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL,
  content TEXT NOT NULL,
  parent_id TEXT REFERENCES "manuals"(id) ON DELETE SET NULL
, sort_key TEXT NOT NULL DEFAULT '', trashed_at INTEGER, locked INTEGER NOT NULL DEFAULT 0);
CREATE TABLE "notes" (
               id TEXT PRIMARY KEY,
               thread_id TEXT NOT NULL,
               text TEXT NOT NULL,
               created_at INTEGER NOT NULL,
               done_at INTEGER
             );
CREATE TABLE notification_settings (
  id INTEGER PRIMARY KEY CHECK(id=1),
  enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
  last_attempt_at INTEGER,
  last_success_at INTEGER,
  last_error TEXT,
  conversation_id TEXT,
  message_id TEXT
);
CREATE TABLE reasoning_audits (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  input_record_id INTEGER REFERENCES history_records(id) ON DELETE SET NULL,
  thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  request_kind TEXT NOT NULL DEFAULT 'inference',
  model TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('in_flight','completed','failed','cancelled')),
  started_at INTEGER NOT NULL,
  finished_at INTEGER,
  input_tokens INTEGER,
  output_tokens INTEGER,
  cached_tokens INTEGER,
  request_id TEXT,
  idx_head INTEGER,
  idx_tail INTEGER,
  error TEXT
, reasoning_effort TEXT, upstream_id TEXT, cost_usd_nanos INTEGER, cost_attempts INTEGER NOT NULL DEFAULT 0);
CREATE TABLE report_jobs (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 date TEXT NOT NULL,
 thread_id TEXT REFERENCES threads(id) ON DELETE CASCADE,
 language TEXT NOT NULL CHECK(language IN ('en','zh')),
 status TEXT NOT NULL CHECK(status IN ('running','completed','failed')),
 completed_threads INTEGER NOT NULL DEFAULT 0,
 total_threads INTEGER NOT NULL,
 phase TEXT NOT NULL DEFAULT 'threads',
 started_at INTEGER NOT NULL,
 finished_at INTEGER,
 error TEXT
, executor_thread_id TEXT REFERENCES threads(id) ON DELETE SET NULL, input_record_id INTEGER REFERENCES history_records(id) ON DELETE SET NULL, source_cutoff INTEGER);
CREATE TABLE report_requests (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 summary_id INTEGER NOT NULL REFERENCES report_summaries(id) ON DELETE CASCADE,
 status TEXT NOT NULL CHECK(status IN ('running','completed','failed')),
 started_at INTEGER NOT NULL,
 finished_at INTEGER,
 input_tokens INTEGER,
 output_tokens INTEGER,
 cached_tokens INTEGER,
 error TEXT
);
CREATE TABLE report_runs (
 input_record_id INTEGER PRIMARY KEY REFERENCES history_records(id) ON DELETE CASCADE,
 executor_thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
 job_id INTEGER REFERENCES report_jobs(id) ON DELETE SET NULL,
 started_at INTEGER NOT NULL,
 read_bytes INTEGER NOT NULL DEFAULT 0,
 generator_json TEXT NOT NULL
);
CREATE TABLE report_snapshots (
 id TEXT PRIMARY KEY,
 job_id INTEGER NOT NULL REFERENCES report_jobs(id) ON DELETE CASCADE,
 thread_id TEXT REFERENCES threads(id) ON DELETE CASCADE,
 source_json TEXT NOT NULL,
 expected_version INTEGER,
 read_cursor INTEGER NOT NULL DEFAULT 0,
 total_units INTEGER,
 read_complete INTEGER NOT NULL DEFAULT 0,
 summary_id INTEGER REFERENCES report_summaries(id) ON DELETE SET NULL,
 write_error TEXT
);
CREATE TABLE report_source_units (
 snapshot_id TEXT NOT NULL REFERENCES report_snapshots(id) ON DELETE CASCADE,
 ordinal INTEGER NOT NULL,
 text TEXT NOT NULL,
 PRIMARY KEY(snapshot_id,ordinal)
);
CREATE TABLE report_summaries (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 job_id INTEGER NOT NULL REFERENCES report_jobs(id) ON DELETE CASCADE,
 date TEXT NOT NULL,
 thread_id TEXT REFERENCES threads(id) ON DELETE CASCADE,
 source_fingerprint TEXT NOT NULL,
 source_manifest TEXT NOT NULL,
 prompt_version INTEGER NOT NULL,
 model TEXT NOT NULL,
 upstream_id TEXT NOT NULL,
 upstream_name TEXT NOT NULL,
 upstream_url TEXT NOT NULL,
 language TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('running','completed','failed')),
 content_json TEXT,
 error TEXT,
 started_at INTEGER NOT NULL,
 finished_at INTEGER
, executor_thread_id TEXT REFERENCES threads(id) ON DELETE SET NULL, input_record_id INTEGER REFERENCES history_records(id) ON DELETE SET NULL, audit_id INTEGER REFERENCES reasoning_audits(id) ON DELETE SET NULL, generator_fingerprint TEXT NOT NULL DEFAULT '', execution_kind TEXT NOT NULL DEFAULT 'legacy');
CREATE TABLE response_states (
  audit_id INTEGER PRIMARY KEY REFERENCES reasoning_audits(id) ON DELETE CASCADE,
  snapshot TEXT NOT NULL
);
CREATE TABLE shared_threads (
 owner_user_id TEXT NOT NULL, thread_id TEXT NOT NULL, grant_id TEXT NOT NULL,
 permission TEXT NOT NULL CHECK(permission='viewer'), revoked_at INTEGER, revision INTEGER NOT NULL,
 shared_at INTEGER NOT NULL, hidden_at INTEGER,
 PRIMARY KEY(owner_user_id,thread_id));
CREATE TABLE shared_workers (
 owner_user_id TEXT NOT NULL, worker_id TEXT NOT NULL, label TEXT NOT NULL,
 grant_id TEXT NOT NULL, revoked_at INTEGER, revision INTEGER NOT NULL,
 created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
 PRIMARY KEY(owner_user_id,worker_id));
CREATE TABLE stats_dirty_hour (
  hour INTEGER PRIMARY KEY
);
CREATE TABLE stats_hour_audit (
  hour INTEGER NOT NULL,
  model TEXT NOT NULL,
  reasoning_effort TEXT NOT NULL DEFAULT '',
  request_kind TEXT NOT NULL,
  status TEXT NOT NULL,
  calls INTEGER NOT NULL,
  input_tokens INTEGER NOT NULL,
  output_tokens INTEGER NOT NULL,
  cached_tokens INTEGER NOT NULL,
  duration_sum INTEGER NOT NULL,
  timed_calls INTEGER NOT NULL,
  PRIMARY KEY (hour,model,reasoning_effort,request_kind,status)
);
CREATE TABLE stats_hour_day (
  hour INTEGER NOT NULL,
  thread_id TEXT NOT NULL,
  records INTEGER NOT NULL,
  inputs INTEGER NOT NULL,
  requests INTEGER NOT NULL,
  tokens INTEGER NOT NULL,
  PRIMARY KEY (hour,thread_id)
);
CREATE TABLE stats_hour_history (
  hour INTEGER NOT NULL,
  kind TEXT NOT NULL,
  records INTEGER NOT NULL,
  payload_bytes INTEGER NOT NULL,
  PRIMARY KEY (hour,kind)
);
CREATE TABLE stats_hour_worker (
  hour INTEGER NOT NULL,
  worker_id TEXT NOT NULL,
  model TEXT NOT NULL DEFAULT '',
  request_kind TEXT NOT NULL DEFAULT '',
  calls INTEGER NOT NULL,
  duration_sum INTEGER NOT NULL,
  timed_calls INTEGER NOT NULL,
  read_bytes INTEGER NOT NULL,
  write_bytes INTEGER NOT NULL,
  label TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (hour,worker_id,model,request_kind)
);
CREATE TABLE stats_pending (
  source TEXT NOT NULL,
  row_id TEXT NOT NULL,
  PRIMARY KEY (source,row_id)
);
CREATE TABLE stats_state (
  key TEXT PRIMARY KEY,
  value INTEGER NOT NULL
);
CREATE TABLE stats_total_audit (
  model TEXT NOT NULL,
  reasoning_effort TEXT NOT NULL DEFAULT '',
  request_kind TEXT NOT NULL,
  status TEXT NOT NULL,
  calls INTEGER NOT NULL,
  input_tokens INTEGER NOT NULL,
  output_tokens INTEGER NOT NULL,
  cached_tokens INTEGER NOT NULL,
  duration_sum INTEGER NOT NULL,
  timed_calls INTEGER NOT NULL,
  PRIMARY KEY (model,reasoning_effort,request_kind,status)
);
CREATE TABLE stats_total_history (
  kind TEXT NOT NULL PRIMARY KEY,
  records INTEGER NOT NULL,
  payload_bytes INTEGER NOT NULL
);
CREATE TABLE stats_total_worker (
  worker_id TEXT NOT NULL,
  model TEXT NOT NULL DEFAULT '',
  request_kind TEXT NOT NULL DEFAULT '',
  calls INTEGER NOT NULL,
  duration_sum INTEGER NOT NULL,
  timed_calls INTEGER NOT NULL,
  read_bytes INTEGER NOT NULL,
  write_bytes INTEGER NOT NULL,
  label TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (worker_id,model,request_kind)
);
CREATE TABLE stats_view_day (
  range TEXT NOT NULL,
  day INTEGER NOT NULL,
  active_threads INTEGER NOT NULL,
  records INTEGER NOT NULL,
  inputs INTEGER NOT NULL,
  requests INTEGER NOT NULL,
  tokens INTEGER NOT NULL,
  PRIMARY KEY (range,day)
);
CREATE TABLE stats_view_model (
  range TEXT NOT NULL,
  model TEXT NOT NULL,
  reasoning_effort TEXT NOT NULL DEFAULT '',
  request_kind TEXT NOT NULL,
  calls INTEGER NOT NULL,
  completed INTEGER NOT NULL,
  in_flight INTEGER NOT NULL,
  failed INTEGER NOT NULL,
  cancelled INTEGER NOT NULL,
  input_tokens INTEGER NOT NULL,
  output_tokens INTEGER NOT NULL,
  cached_tokens INTEGER NOT NULL,
  duration_sum INTEGER NOT NULL,
  timed_calls INTEGER NOT NULL,
  PRIMARY KEY (range,model,reasoning_effort,request_kind)
);
CREATE TABLE stats_view_totals (
  range TEXT PRIMARY KEY,
  generated_at INTEGER NOT NULL,
  backfilling INTEGER NOT NULL,
  history_records INTEGER NOT NULL,
  history_payload_bytes INTEGER NOT NULL,
  history_checkpoints INTEGER NOT NULL,
  latest_record_at INTEGER
);
CREATE TABLE stats_view_worker (
  range TEXT NOT NULL,
  worker_id TEXT NOT NULL,
  model TEXT NOT NULL DEFAULT '',
  request_kind TEXT NOT NULL DEFAULT '',
  calls INTEGER NOT NULL,
  duration_sum INTEGER NOT NULL,
  timed_calls INTEGER NOT NULL,
  read_bytes INTEGER NOT NULL,
  write_bytes INTEGER NOT NULL,
  label TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (range,worker_id,model,request_kind)
);
CREATE TABLE thread_defaults (
  id INTEGER PRIMARY KEY CHECK(id=1),
  model TEXT NOT NULL,
  reasoning_effort TEXT NOT NULL CHECK(reasoning_effort IN ('none','low','medium','high','xhigh','max')),
  service_tier_fast INTEGER NOT NULL CHECK(service_tier_fast IN (0,1))
, web_search INTEGER NOT NULL DEFAULT 1, image_generation INTEGER NOT NULL DEFAULT 1, context_budget_tokens INTEGER NOT NULL DEFAULT 200000, upstream_id TEXT, minimal_mode INTEGER NOT NULL DEFAULT 0, image_generation_model TEXT NOT NULL DEFAULT '', max_loaded_manuals INTEGER NOT NULL DEFAULT 12, audio_transcription_model TEXT, initial_manual_ids TEXT NOT NULL DEFAULT '[]', budget_usd_nanos INTEGER NOT NULL DEFAULT 0);
CREATE TABLE thread_grants (
 thread_id TEXT NOT NULL, grantee_user_id TEXT NOT NULL, grant_id TEXT NOT NULL,
 permission TEXT NOT NULL DEFAULT 'viewer' CHECK(permission='viewer'),
 revoked_at INTEGER, revision INTEGER NOT NULL, synced_revision INTEGER NOT NULL DEFAULT 0,
 sync_attempted_at INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
 PRIMARY KEY(thread_id,grantee_user_id));
CREATE TABLE "thread_manual_loads" (
  thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  manual_id TEXT NOT NULL,
  loaded_at INTEGER NOT NULL,
  PRIMARY KEY(thread_id, manual_id)
);
CREATE TABLE thread_presets (
  name TEXT PRIMARY KEY,
  settings TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
, use_when TEXT NOT NULL DEFAULT '');
CREATE TABLE "threads" (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  model TEXT NOT NULL,
  reasoning_effort TEXT NOT NULL DEFAULT 'medium' CHECK(reasoning_effort IN ('none','low','medium','high','xhigh','max')),
  service_tier_fast INTEGER NOT NULL DEFAULT 0 CHECK(service_tier_fast IN (0,1)),
  status TEXT NOT NULL CHECK(status IN ('idle','running','failed')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
, retry_count INTEGER NOT NULL DEFAULT 0, next_retry_at INTEGER, web_search INTEGER NOT NULL DEFAULT 1, image_generation INTEGER NOT NULL DEFAULT 1, context_budget_tokens INTEGER, upstream_id TEXT, minimal_mode INTEGER, purpose TEXT NOT NULL DEFAULT 'work' CHECK(purpose IN ('work','reports')), archived_at INTEGER, created_by TEXT NOT NULL DEFAULT 'web' CHECK(created_by IN ('web','api')), api_key_id TEXT, external_ref TEXT, image_generation_model TEXT, max_loaded_manuals INTEGER, audio_transcription_model TEXT, blocked INTEGER NOT NULL DEFAULT 0 CHECK(blocked IN (0,1)), initial_manual_ids TEXT, budget_usd_nanos INTEGER, parent_thread_id TEXT REFERENCES threads(id) ON DELETE CASCADE, preset_name TEXT);
CREATE TABLE upstreams (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  base_url TEXT NOT NULL,
  api_key TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE user_rollup (
  id INTEGER PRIMARY KEY CHECK(id=1),
  requests INTEGER NOT NULL DEFAULT 0,
  input_tokens INTEGER NOT NULL DEFAULT 0,
  output_tokens INTEGER NOT NULL DEFAULT 0,
  cached_tokens INTEGER NOT NULL DEFAULT 0,
  history_records INTEGER NOT NULL DEFAULT 0,
  threads INTEGER NOT NULL DEFAULT 0,
  workers INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE "worker_calls" (
  id TEXT PRIMARY KEY,
  worker_id TEXT NOT NULL REFERENCES workers(id),
  thread_id TEXT NOT NULL,
  input_record_id INTEGER,
  name TEXT NOT NULL,
  arguments_json TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('queued','delivered','cancelled','completed','failed')),
  result_json TEXT,
  created_at INTEGER NOT NULL,
  started_at INTEGER,
  worker_label TEXT,
  worker_hostname TEXT,
  worker_version TEXT,
  worker_resource_json TEXT,
  output_record_id INTEGER,
  completed_at INTEGER,
  error TEXT
, responses_call_id TEXT NOT NULL DEFAULT '', responses_output_type TEXT NOT NULL DEFAULT 'function_call_output', worker_boot_id TEXT, received_at INTEGER, caller_user_id TEXT, grant_id TEXT, delivery_attempted_at INTEGER NOT NULL DEFAULT 0, dispatch_retry_at INTEGER NOT NULL DEFAULT 0, output_discarded INTEGER NOT NULL DEFAULT 0, late_output_record_id INTEGER, failure_code TEXT, late_result INTEGER NOT NULL DEFAULT 0, late_output_discarded INTEGER NOT NULL DEFAULT 0, cancel_notified_at INTEGER, cancel_requested_at INTEGER, machine_id TEXT, exe_call_id TEXT, exe_envelope TEXT);
CREATE TABLE worker_checks (
 id TEXT PRIMARY KEY, worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
 created_at INTEGER NOT NULL, delivered_at INTEGER, completed_at INTEGER, result_json TEXT
, received_at INTEGER);
CREATE TABLE worker_grants (
 worker_id TEXT NOT NULL REFERENCES workers(id), grantee_user_id TEXT NOT NULL,
 grant_id TEXT NOT NULL, revoked_at INTEGER, revision INTEGER NOT NULL,
 synced_revision INTEGER NOT NULL DEFAULT 0, sync_attempted_at INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
 PRIMARY KEY(worker_id,grantee_user_id));
CREATE TABLE workers (
  id TEXT PRIMARY KEY,
  label TEXT NOT NULL,
  token_hash TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL,
  last_seen_at INTEGER,
  status TEXT NOT NULL DEFAULT 'offline' CHECK(status IN ('online','offline')),
  resource_json TEXT,
  hostname TEXT,
  version TEXT
, boot_id TEXT, upgrade_id TEXT, upgrade_version TEXT, upgrade_status TEXT, upgrade_error TEXT, deleted_at INTEGER, platform TEXT, kind TEXT NOT NULL DEFAULT 'worker', exe_address TEXT);
CREATE INDEX history_records_created_id
  ON history_records(created_at,id);
CREATE INDEX history_records_insight_range
  ON history_records(created_at,kind,thread_id,length(CAST(payload AS BLOB)));
CREATE INDEX history_records_thread_created ON history_records(thread_id,id);
CREATE INDEX history_records_thread_kind_created
  ON history_records(thread_id,kind,id);
CREATE INDEX history_shared_intent_thread
  ON history_records(thread_id) WHERE worker_call_id IS NOT NULL
    AND worker_output_phase IS NULL
    AND worker_owner_user_id IS NOT NULL AND worker_owner_user_id<>'';
CREATE INDEX history_worker_intent ON history_records(worker_call_id) WHERE worker_call_id IS NOT NULL AND worker_output_phase IS NULL;
CREATE UNIQUE INDEX history_worker_origin ON history_records(worker_owner_user_id,worker_call_id,worker_output_phase) WHERE worker_output_phase IS NOT NULL;
CREATE INDEX machines_enabled_created ON machines(enabled,created_at);
CREATE INDEX reasoning_audits_cost_pending
  ON reasoning_audits(id DESC)
  WHERE cost_usd_nanos IS NULL AND request_id IS NOT NULL AND upstream_id IS NOT NULL;
CREATE INDEX reasoning_audits_input_record
  ON reasoning_audits(input_record_id);
CREATE INDEX reasoning_audits_started_at
  ON reasoning_audits(started_at);
CREATE INDEX reasoning_audits_status_started ON reasoning_audits(status,started_at DESC);
CREATE INDEX reasoning_audits_thread_id
  ON reasoning_audits(thread_id,id);
CREATE INDEX reasoning_audits_thread_started ON reasoning_audits(thread_id,started_at DESC);
CREATE UNIQUE INDEX report_jobs_one_running ON report_jobs((1)) WHERE status='running';
CREATE INDEX report_requests_summary ON report_requests(summary_id,id);
CREATE INDEX report_runs_job ON report_runs(job_id);
CREATE UNIQUE INDEX report_snapshot_scope ON report_snapshots(job_id,COALESCE(thread_id,''));
CREATE INDEX report_summaries_scope ON report_summaries(date,thread_id,id DESC);
CREATE INDEX shared_threads_discovery ON shared_threads((hidden_at IS NOT NULL),shared_at DESC,owner_user_id DESC,thread_id DESC) WHERE revoked_at IS NULL;
CREATE INDEX thread_grants_unsynced ON thread_grants(sync_attempted_at,updated_at,thread_id,grantee_user_id) WHERE revision>synced_revision;
CREATE UNIQUE INDEX threads_one_report_thread ON threads(purpose) WHERE purpose='reports';
CREATE INDEX threads_parent ON threads(parent_thread_id, updated_at DESC);
CREATE INDEX worker_calls_cancel_notice ON worker_calls(worker_id,worker_boot_id,completed_at,id) WHERE cancel_notified_at IS NULL AND (status='cancelled' OR cancel_requested_at IS NOT NULL);
CREATE INDEX worker_calls_created ON worker_calls(created_at DESC,id DESC);
CREATE INDEX worker_calls_delivered ON worker_calls(worker_id,worker_boot_id,created_at,id) WHERE status='delivered';
CREATE INDEX worker_calls_delivery ON worker_calls(worker_id,status,created_at);
CREATE INDEX worker_calls_exe_pending ON worker_calls(created_at,id)
         WHERE status IN ('queued','delivered') OR (cancel_requested_at IS NOT NULL AND cancel_notified_at IS NULL);
CREATE UNIQUE INDEX worker_calls_foreign_origin ON worker_calls(caller_user_id,thread_id,input_record_id,responses_call_id) WHERE caller_user_id IS NOT NULL;
CREATE INDEX worker_calls_insight_range
  ON worker_calls(created_at,worker_id,thread_id,caller_user_id,input_record_id,completed_at,worker_label,length(CAST(arguments_json AS BLOB)),length(CAST(COALESCE(result_json, '') AS BLOB)));
CREATE INDEX worker_calls_machine
  ON worker_calls(machine_id,created_at) WHERE machine_id IS NOT NULL;
CREATE INDEX worker_calls_pending_output ON worker_calls(delivery_attempted_at,created_at,id) WHERE caller_user_id IS NOT NULL AND status IN ('completed','failed','cancelled') AND ((output_record_id IS NULL AND output_discarded=0) OR (late_result=1 AND result_json IS NOT NULL AND late_output_record_id IS NULL AND late_output_discarded=0));
CREATE INDEX worker_calls_queued ON worker_calls(worker_id,MAX(created_at,dispatch_retry_at),created_at,id) WHERE status='queued';
CREATE INDEX worker_calls_status_created ON worker_calls(status,created_at DESC,id DESC);
CREATE INDEX worker_calls_thread_created ON worker_calls(thread_id,created_at DESC);
CREATE INDEX worker_calls_worker_created ON worker_calls(worker_id,created_at DESC,id DESC);
CREATE INDEX worker_checks_worker ON worker_checks(worker_id,created_at DESC);
CREATE INDEX worker_grants_unsynced ON worker_grants(sync_attempted_at,updated_at,worker_id,grantee_user_id) WHERE revision>synced_revision;
CREATE TRIGGER report_executor_delete BEFORE DELETE ON threads WHEN OLD.purpose='reports' BEGIN
 UPDATE report_jobs SET status='failed',finished_at=unixepoch(),error='Report Thread deleted; saved reports retained' WHERE executor_thread_id=OLD.id AND status='running';
 DELETE FROM report_snapshots WHERE job_id IN (SELECT id FROM report_jobs WHERE executor_thread_id=OLD.id);
END;
CREATE TRIGGER reports_delete_derived_day BEFORE DELETE ON threads BEGIN
 DELETE FROM report_summaries WHERE thread_id IS NULL AND date IN (
   SELECT date FROM report_summaries WHERE thread_id=OLD.id
 );
END;
CREATE TRIGGER threads_revoke_shares BEFORE DELETE ON threads BEGIN
 UPDATE thread_grants SET revoked_at=unixepoch(),updated_at=unixepoch(),revision=revision+1
 WHERE thread_id=OLD.id AND revoked_at IS NULL;
END;
CREATE TRIGGER user_rollup_audit_delete AFTER DELETE ON reasoning_audits BEGIN
  UPDATE user_rollup SET
    requests = requests - 1,
    input_tokens = input_tokens - COALESCE(OLD.input_tokens,0),
    output_tokens = output_tokens - COALESCE(OLD.output_tokens,0),
    cached_tokens = cached_tokens - COALESCE(OLD.cached_tokens,0)
  WHERE id=1;
END;
CREATE TRIGGER user_rollup_audit_insert AFTER INSERT ON reasoning_audits BEGIN
  UPDATE user_rollup SET
    requests = requests + 1,
    input_tokens = input_tokens + COALESCE(NEW.input_tokens,0),
    output_tokens = output_tokens + COALESCE(NEW.output_tokens,0),
    cached_tokens = cached_tokens + COALESCE(NEW.cached_tokens,0)
  WHERE id=1;
END;
CREATE TRIGGER user_rollup_audit_tokens AFTER UPDATE OF input_tokens,output_tokens,cached_tokens ON reasoning_audits BEGIN
  UPDATE user_rollup SET
    input_tokens = input_tokens + COALESCE(NEW.input_tokens,0) - COALESCE(OLD.input_tokens,0),
    output_tokens = output_tokens + COALESCE(NEW.output_tokens,0) - COALESCE(OLD.output_tokens,0),
    cached_tokens = cached_tokens + COALESCE(NEW.cached_tokens,0) - COALESCE(OLD.cached_tokens,0)
  WHERE id=1;
END;
CREATE TRIGGER user_rollup_history_delete AFTER DELETE ON history_records BEGIN
  UPDATE user_rollup SET history_records = history_records - 1 WHERE id=1;
END;
CREATE TRIGGER user_rollup_history_insert AFTER INSERT ON history_records BEGIN
  UPDATE user_rollup SET history_records = history_records + 1 WHERE id=1;
END;
CREATE TRIGGER user_rollup_thread_delete AFTER DELETE ON threads BEGIN
  UPDATE user_rollup SET threads = threads - 1 WHERE id=1;
END;
CREATE TRIGGER user_rollup_thread_insert AFTER INSERT ON threads BEGIN
  UPDATE user_rollup SET threads = threads + 1 WHERE id=1;
END;
CREATE TRIGGER user_rollup_worker_delete AFTER DELETE ON workers BEGIN
  UPDATE user_rollup SET workers = workers - (CASE WHEN OLD.deleted_at IS NULL THEN 1 ELSE 0 END) WHERE id=1;
END;
CREATE TRIGGER user_rollup_worker_insert AFTER INSERT ON workers BEGIN
  UPDATE user_rollup SET workers = workers + (CASE WHEN NEW.deleted_at IS NULL THEN 1 ELSE 0 END) WHERE id=1;
END;
CREATE TRIGGER user_rollup_worker_update AFTER UPDATE OF deleted_at ON workers BEGIN
  UPDATE user_rollup SET workers = workers
    + (CASE WHEN NEW.deleted_at IS NULL THEN 1 ELSE 0 END)
    - (CASE WHEN OLD.deleted_at IS NULL THEN 1 ELSE 0 END)
  WHERE id=1;
END;
PRAGMA user_version=65;
ALTER TABLE threads ADD COLUMN search_model TEXT;
ALTER TABLE thread_defaults ADD COLUMN search_model TEXT;
PRAGMA user_version=66;

-- Schema 67 moves the account's endpoint into `integration_settings` and drops
-- the `upstreams` table it used to live in.
ALTER TABLE integration_settings ADD COLUMN norm_base_url TEXT NOT NULL DEFAULT 'https://norm.ntnl.io/v1';
ALTER TABLE integration_settings ADD COLUMN norm_api_key TEXT NOT NULL DEFAULT '';

-- Schema 67: the account's endpoint replaces the `upstreams` table.
--
-- Only Norm may be reached from here on, so "which endpoint does this Thread
-- use" is no longer a choice anyone can make. What the table still holds is one
-- fact per account -- the Norm consumer key that account runs on -- and it
-- belongs in `integration_settings`, beside the other account credentials, not
-- in a table with a per-Thread foreign key and a model catalog per row.
--
-- Priority: a Norm row (the account default first, then the most recently
-- updated), then a NormAI row, and nothing else: a key minted for some
-- third-party endpoint must never be transplanted into the account slot and
-- sent to norm.ntnl.io.
INSERT INTO integration_settings(id, updated_at)
SELECT 1, CAST(strftime('%s','now') AS INTEGER)
 WHERE NOT EXISTS (SELECT 1 FROM integration_settings WHERE id=1);
WITH reachable AS (
  SELECT u.id, u.base_url, u.api_key, u.updated_at,
         lower(substr(u.base_url, instr(u.base_url,'://')+3)) AS authority
    FROM upstreams u
),
candidate AS (
  SELECT r.base_url, r.api_key FROM reachable r
   WHERE r.authority IN ('norm.ntnl.io','normai.ntnl.io')
      OR r.authority LIKE 'norm.ntnl.io/%'
      OR r.authority LIKE 'normai.ntnl.io/%'
   ORDER BY CASE WHEN r.authority='norm.ntnl.io' OR r.authority LIKE 'norm.ntnl.io/%' THEN 0 ELSE 1 END,
            CASE WHEN r.id=(SELECT upstream_id FROM thread_defaults WHERE id=1) THEN 0 ELSE 1 END,
            r.updated_at DESC, r.id
   LIMIT 1
)
UPDATE integration_settings
   SET norm_base_url=(SELECT base_url FROM candidate),
       norm_api_key =(SELECT api_key  FROM candidate),
       updated_at   =CAST(strftime('%s','now') AS INTEGER)
 WHERE id=1 AND EXISTS (SELECT 1 FROM candidate);
DROP TABLE upstreams;
PRAGMA user_version=67;

-- Schema 68 retires the per-call endpoint id: the address is the account's, so
-- a call that started before the address changed is the whole of what the
-- replay barrier needs.
ALTER TABLE integration_settings ADD COLUMN norm_base_url_changed_at INTEGER NOT NULL DEFAULT 0;

INSERT INTO history_records(thread_id,kind,payload,created_at)
SELECT t.id,'activity',
       json_object('type','model_switch',
                   'from',json_object('model',a.model),
                   'to',json_object('model',t.model),
                   'endpoint_changed',json('true'),
                   'role','system',
                   'content','Model switched: '||a.model||' to '||t.model),
       CAST(strftime('%s','now') AS INTEGER)
  FROM threads t
  JOIN reasoning_audits a ON a.id=(SELECT r.id FROM reasoning_audits r
                                    WHERE r.thread_id=t.id ORDER BY r.id DESC LIMIT 1)
 WHERE a.upstream_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM integration_settings s
                WHERE s.id=1 AND s.norm_api_key<>''
                  AND a.upstream_id <> lower(substr(s.norm_base_url, instr(s.norm_base_url,'://')+3)));
DROP INDEX IF EXISTS reasoning_audits_cost_pending;
ALTER TABLE reasoning_audits DROP COLUMN upstream_id;
ALTER TABLE threads DROP COLUMN upstream_id;
ALTER TABLE thread_defaults DROP COLUMN upstream_id;
PRAGMA user_version=69;
