import type { JsonSchemaObject } from '@hub/ui';

export type PortalAdminRole = 'hub_admin' | 'hub_operator' | 'hub_auditor';

export interface PortalAdminUser {
  id: string;
  sim_asn_user_id: string | null;
  email: string | null;
  display_name: string;
  role: PortalAdminRole | string;
  is_break_glass: boolean;
  last_login_at?: string | null;
}

export interface ExpiringCredentialAlert {
  id: string;
  integration_id: string;
  integration_code: string;
  integration_name: string;
  slot: string;
  key_version: string;
  expires_at: string;
  days_remaining: number;
}

export interface RunningSyncJobSummary {
  id: string;
  integration_code: string;
  integration_name: string;
  endpoint_code: string;
  status: string;
  started_at: string | null;
  created_at: string;
  counts: SyncCountsSummary;
}

export interface SyncCountsSummary {
  read: number;
  created: number;
  updated: number;
  skipped: number;
  failed: number;
  source_total?: number | null;
  total_discrepancy?: number | null;
  pages_skipped_detected?: boolean;
}

export interface DashboardApplicationOption {
  code: string;
  name: string;
}

export interface PortalDashboardData {
  integrations: {
    total: number;
    active: number;
    testing: number;
    draft: number;
    disabled: number;
  };
  applications: {
    total: number;
    active: number;
    suspended: number;
  };
  sync_24h: {
    total: number;
    succeeded: number;
    partial: number;
    failed: number;
    running: number;
    pending: number;
    success_rate_pct: number;
  };
  expiring_credentials: ExpiringCredentialAlert[];
  running_jobs: RunningSyncJobSummary[];
  recent_integrations: PortalIntegrationRow[];
  application_options?: DashboardApplicationOption[];
  selected_application?: string | null;
  generated_at: string;
}

export interface PortalApplicationCredential {
  id: string;
  application_id: string;
  name: string;
  client_id: string;
  scopes: string[];
  token_version: number;
  expires_at: string | null;
  revoked_at: string | null;
  last_used_at: string | null;
  created_at: string;
}

export interface PortalApplicationRow {
  id: string;
  code: string;
  name: string;
  owner_unit: string;
  description: string | null;
  status: string;
  redirect_uris: string[];
  integration_count: number;
  credentials: PortalApplicationCredential[];
  created_at: string;
  updated_at: string;
  [key: string]: unknown;
}

export interface PortalAdapterInfo {
  key: string;
  name: string;
  kind: string;
  version: string;
  description: string | null;
  config_schema: JsonSchemaObject;
}

export interface PortalIntegrationRow {
  id: string;
  application_id: string | null;
  application_code: string | null;
  application_name: string | null;
  adapter_key: string;
  adapter_name: string;
  code: string;
  name: string;
  category: string;
  base_url: string | null;
  auth_type: string;
  status: string;
  timeout_ms: number;
  config: Record<string, unknown>;
  endpoint_count: number;
  active_credential_count: number;
  updated_at: string;
  created_at: string;
  [key: string]: unknown;
}

/** Representasi kredensial write-only: tidak pernah memuat nilai rahasia. */
export interface PortalCredentialSlot {
  id: string;
  slot: string;
  status: string;
  key_version: string;
  not_before: string | null;
  expires_at: string | null;
  rotated_at: string | null;
  last_used_at: string | null;
  created_at: string;
  [key: string]: unknown;
}

export interface PortalEndpointRow {
  id: string;
  integration_id: string;
  code: string;
  method: string;
  path: string;
  direction: 'inbound' | 'outbound' | string;
  resource: string | null;
  pagination: Record<string, unknown> | null;
  [key: string]: unknown;
}

export interface PortalFieldMappingRow {
  id: string;
  endpoint_id: string;
  source_path: string;
  target_path: string;
  transform: string | null;
  is_required: boolean;
  default_value: string | null;
  [key: string]: unknown;
}

export interface PortalValueLookupRow {
  id: string;
  integration_id: string;
  name: string;
  mapping: Record<string, unknown>;
  [key: string]: unknown;
}

export interface PortalConnectionStage {
  stage: string;
  label: string;
  ok: boolean;
  duration_ms: number;
  detail: string;
}

export interface PortalConnectionTestResult {
  ok: boolean;
  integration_status: string;
  tested_at: string;
  stages: PortalConnectionStage[];
}

export interface PortalMappingPreviewRow {
  index: number;
  ok: boolean;
  external_id: string | null;
  mapped: Record<string, unknown> | null;
  checksum: string | null;
  error: string | null;
}

export interface PortalRecommendedMapping {
  source_path: string;
  target_path: string;
  transform: string | null;
  is_required: boolean;
  default_value: string | null;
}

export interface PortalSyncJobRow {
  id: string;
  integration_id: string;
  integration_code: string;
  integration_name: string;
  endpoint_code: string;
  direction: string;
  status: string;
  priority: number;
  attempt: number;
  counts: SyncCountsSummary;
  error_code: string | null;
  error_message: string | null;
  started_at: string | null;
  finished_at: string | null;
  created_at: string;
  [key: string]: unknown;
}

export interface PortalWebhookSubscriptionRow {
  id: string;
  application_id: string;
  application_code: string;
  application_name: string;
  event: string;
  target_url: string;
  active: boolean;
  created_at: string;
  [key: string]: unknown;
}

export interface PortalWebhookDeliveryRow {
  id: string;
  subscription_id: string;
  event: string;
  status: string;
  attempts: number;
  response_code: number | null;
  next_attempt_at: string | null;
  delivered_at: string | null;
  created_at: string;
  [key: string]: unknown;
}

export interface PortalIntegrationLogRow {
  id: number;
  application_id: string | null;
  integration_id: string | null;
  integration_code: string | null;
  correlation_id: string | null;
  phase: string;
  status: string;
  duration_ms: number | null;
  request_meta: Record<string, unknown> | null;
  response_meta: Record<string, unknown> | null;
  created_at: string;
  [key: string]: unknown;
}

export interface PortalAuditEventRow {
  id: number;
  actor_type: string;
  actor_id: string | null;
  action: string;
  target_type: string;
  target_id: string;
  changes: Record<string, unknown> | null;
  ip: string | null;
  correlation_id: string | null;
  created_at: string;
  [key: string]: unknown;
}

export interface PaginationMeta {
  page: number;
  per_page: number;
  total: number;
  pages: number;
}

export interface DeveloperEndpointDoc {
  method: string;
  path: string;
  scope: string;
  summary: string;
  headers?: string[];
  request_example?: string;
  response_example: string;
  notes?: string[];
}

export interface DeveloperDomainDoc {
  key: string;
  title: string;
  badge: string;
  description: string;
  endpoints: DeveloperEndpointDoc[];
}

export const PORTAL_ROLE_LABELS: Record<string, string> = {
  hub_admin: 'Admin HUB',
  hub_operator: 'Operator HUB',
  hub_auditor: 'Auditor HUB',
};

export function getPortalRoleLabel(role: string | null | undefined): string {
  if (!role) return 'Pengunjung';
  return PORTAL_ROLE_LABELS[role] ?? role;
}

export function isPortalAdmin(role: string | null | undefined): boolean {
  return role === 'hub_admin';
}

export function canPortalOperate(role: string | null | undefined): boolean {
  return role === 'hub_admin' || role === 'hub_operator';
}

export function formatDateTimeId(iso: string | null | undefined): string {
  if (!iso) return '—';
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  return new Intl.DateTimeFormat('id-ID', {
    dateStyle: 'medium',
    timeStyle: 'short',
  }).format(dt);
}
