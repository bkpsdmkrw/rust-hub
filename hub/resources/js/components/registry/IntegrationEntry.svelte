<script lang="ts">
  import EntryRow from '../ui/EntryRow.svelte';
  import { formatNumberId, getAuthTypeLabel, type PublicIntegrationSummary } from '../../types/hub';

  interface Props {
    item: PublicIntegrationSummary;
    headingLevel?: 'h2' | 'h3';
  }

  let { item, headingLevel }: Props = $props();
</script>

<EntryRow
  title={item.name}
  code={item.code}
  status={item.status}
  subtitle={item.adapter_name}
  {headingLevel}
  meta={[
    { label: 'Kepemilikan', value: item.ownership_label },
    { label: 'Autentikasi', value: getAuthTypeLabel(item.auth_type), mono: true },
    { label: 'Endpoint', value: formatNumberId(item.endpoint_count), mono: true },
    { label: 'Kategori', value: item.category, mono: true },
  ]}
/>
