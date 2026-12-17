<script lang="ts">
  import EntryRow from '../ui/EntryRow.svelte';
  import { formatNumberId, type PublicApplicationSummary } from '../../types/hub';

  interface Props {
    item: PublicApplicationSummary;
    headingLevel?: 'h2' | 'h3';
  }

  let { item, headingLevel }: Props = $props();
</script>

<EntryRow
  title={item.name}
  code={item.code}
  status={item.status}
  subtitle={item.owner_unit}
  description={item.description}
  {headingLevel}
  meta={[
    { label: 'Integrasi khusus aplikasi', value: formatNumberId(item.integration_count), mono: true },
  ]}
/>
