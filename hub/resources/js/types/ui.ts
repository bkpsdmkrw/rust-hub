export interface TabItem {
  value: string;
  label: string;
  icon?: string;
  count?: number;
}

export interface MetaItem {
  label: string;
  value: string | number;
  /** Tampilkan nilai dengan font monospace (angka, ID, kode). */
  mono?: boolean;
}

/** Opsi generik untuk komponen pilihan (SelectSearch). */
export interface SelectOption {
  value: string;
  label: string;
  /** Teks bantu satu baris di bawah label (ikut dicari). */
  description?: string;
  disabled?: boolean;
}
