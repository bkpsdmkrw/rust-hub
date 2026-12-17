import type { BkFlashBag } from '@bkpsdm/ui-kit-svelte';
import type { SelectOption } from './ui';

export interface ApplicationCounts {
  total: number;
  active: number;
  suspended: number;
  archived: number;
}

export interface IntegrationCounts {
  total: number;
  active: number;
  testing: number;
  draft: number;
  disabled: number;
  platform_owned: number;
  app_owned: number;
}

export interface AdapterCounts {
  total: number;
  custom: number;
  generic: number;
}

export interface EndpointCounts {
  total: number;
  inbound: number;
  outbound: number;
}

export interface HubOverviewMetrics {
  applications: ApplicationCounts;
  integrations: IntegrationCounts;
  adapters: AdapterCounts;
  endpoints: EndpointCounts;
  database_ok: boolean;
}

export interface ServiceCoverageRow {
  adapter_key: string;
  adapter_name: string;
  adapter_kind: 'custom' | 'generic' | string;
  adapter_version: string;
  description: string | null;
  integration_count: number;
  active_count: number;
  testing_count: number;
  draft_count: number;
  disabled_count: number;
  endpoint_count: number;
  readiness: 'active' | 'testing' | 'draft' | 'ready' | string;
}

export interface PublicApplicationSummary {
  code: string;
  name: string;
  owner_unit: string;
  description: string | null;
  status: 'active' | 'suspended' | 'archived' | string;
  integration_count: number;
  created_at: string;
}

export interface PublicIntegrationSummary {
  code: string;
  name: string;
  adapter_key: string;
  adapter_name: string;
  category: string;
  auth_type: string;
  status: 'active' | 'testing' | 'draft' | 'disabled' | string;
  ownership_label: string;
  ownership_kind: 'platform' | 'application' | string;
  endpoint_count: number;
  updated_at: string;
}

export interface RegistryLookupResult {
  kind: 'application' | 'integration' | string;
  code: string;
  name: string;
  status: string;
  meta_primary: string;
  meta_secondary: string;
  description: string | null;
}

export interface CatalogFilters {
  q: string;
  status: string;
  adapter: string;
  tab: 'integrations' | 'applications' | string;
}

export interface SystemHealthSummary {
  database: 'ok' | 'error' | string;
  version: string;
}

export interface HubPageSharedProps {
  ui_kit?: {
    brand?: { name?: string; sub?: string };
    flash?: BkFlashBag;
  };
  app_name?: string;
  current_path?: string;
  system_health?: SystemHealthSummary;
  [key: string]: unknown;
}

export interface StatusPresentation {
  label: string;
  badgeType: 'primary' | 'success' | 'info' | 'warning' | 'danger' | 'outline';
  soft: boolean;
}

export const HUB_STATUS_MAP: Record<string, StatusPresentation> = {
  active: { label: 'Aktif', badgeType: 'success', soft: true },
  testing: { label: 'Uji Coba', badgeType: 'info', soft: true },
  draft: { label: 'Draf', badgeType: 'outline', soft: false },
  ready: { label: 'Siap Dikonfigurasi', badgeType: 'primary', soft: true },
  disabled: { label: 'Nonaktif', badgeType: 'danger', soft: true },
  suspended: { label: 'Ditangguhkan', badgeType: 'warning', soft: true },
  archived: { label: 'Diarsipkan', badgeType: 'outline', soft: false },
};

export function getStatusPresentation(status: string): StatusPresentation {
  return HUB_STATUS_MAP[status] ?? { label: status, badgeType: 'outline', soft: false };
}

export const INTEGRATION_STATUS_OPTIONS: SelectOption[] = [
  { value: 'active', label: 'Aktif' },
  { value: 'testing', label: 'Uji Coba' },
  { value: 'draft', label: 'Draf' },
  { value: 'disabled', label: 'Nonaktif' },
];

export const APPLICATION_STATUS_OPTIONS: SelectOption[] = [
  { value: 'active', label: 'Aktif' },
  { value: 'suspended', label: 'Ditangguhkan' },
  { value: 'archived', label: 'Diarsipkan' },
];

export const AUTH_TYPE_LABELS: Record<string, string> = {
  none: 'Tanpa Auth',
  api_key: 'API Key',
  bearer: 'Bearer Token',
  basic: 'Basic Auth',
  oauth2_cc: 'OAuth2 Client Credentials',
  siasn_oauth2: 'SI-ASN BKN (Basic + OAuth2 + Static Token)',
};

export function getAuthTypeLabel(authType: string): string {
  return AUTH_TYPE_LABELS[authType] ?? authType;
}

export function formatNumberId(value: number | null | undefined): string {
  return new Intl.NumberFormat('id-ID').format(value ?? 0);
}
