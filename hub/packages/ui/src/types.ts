import type { Snippet } from 'svelte';

export interface BkDataTableColumn<T = Record<string, unknown>> {
  key: string;
  label: string;
  align?: 'left' | 'center' | 'right';
  sortable?: boolean;
  width?: string;
  mono?: boolean;
  render?: (row: T) => string | number | null | undefined;
  cell?: Snippet<[T, BkDataTableColumn<T>]>;
}

export interface BkDataTableSort {
  key: string;
  dir: 'asc' | 'desc';
}

export interface BkDataTablePagination {
  page: number;
  perPage: number;
  total: number;
  pages?: number;
}

export interface BkTreeNode {
  id: string;
  label: string;
  icon?: string;
  badge?: string;
  meta?: string;
  mono?: boolean;
  children?: BkTreeNode[];
  data?: unknown;
}

export interface BkDateRangeValue {
  value: string;
  endValue: string;
}

export interface BkSearchSuggestion {
  id: string;
  label: string;
  meta?: string;
}

export interface BkStepperStep {
  key: string;
  label: string;
  description?: string;
}

export interface JsonSchemaProperty {
  type?: 'string' | 'integer' | 'number' | 'boolean' | 'object' | 'array' | string;
  format?: string;
  title?: string;
  description?: string;
  default?: unknown;
  enum?: Array<string | number>;
  minimum?: number;
  maximum?: number;
  minLength?: number;
  maxLength?: number;
  placeholder?: string;
  readOnly?: boolean;
  writeOnly?: boolean;
}

export interface JsonSchemaObject {
  type?: string;
  required?: string[];
  properties?: Record<string, JsonSchemaProperty>;
}
