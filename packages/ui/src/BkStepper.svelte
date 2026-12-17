<script lang="ts">
  import type { Snippet } from 'svelte';
  import { BkButton, BkSteps } from '@bkpsdm/ui-kit-svelte';
  import type { BkStepperStep } from './types.js';

  interface Props {
    steps: BkStepperStep[];
    activeStep?: number;
    canProceed?: boolean;
    submitting?: boolean;
    submitLabel?: string;
    nextLabel?: string;
    prevLabel?: string;
    onStepChange?: (step: number) => void;
    onSubmit?: () => void;
    children?: Snippet<[number, BkStepperStep]>;
    actions?: Snippet;
    class?: string;
  }

  let {
    steps,
    activeStep = $bindable(0),
    canProceed = true,
    submitting = false,
    submitLabel = 'Simpan',
    nextLabel = 'Lanjut',
    prevLabel = 'Sebelumnya',
    onStepChange,
    onSubmit,
    children,
    actions,
    class: className = '',
  }: Props = $props();

  const stepLabels = $derived(steps.map((s) => s.label));
  const currentStep = $derived(steps[activeStep] ?? steps[0]);
  const isFirst = $derived(activeStep <= 0);
  const isLast = $derived(activeStep >= steps.length - 1);

  function goTo(idx: number) {
    const clamped = Math.max(0, Math.min(steps.length - 1, idx));
    activeStep = clamped;
    onStepChange?.(clamped);
  }
</script>

<div class={['bk-stepper', className].filter(Boolean).join(' ')}>
  <BkSteps items={stepLabels} active={activeStep} />

  {#if currentStep}
    <div class="bk-stepper-body">
      {#if currentStep.description}
        <p class="bk-hub-section-sub bk-mb-2">{currentStep.description}</p>
      {/if}
      {@render children?.(activeStep, currentStep)}
    </div>
  {/if}

  <div class="bk-stepper-foot">
    <div>
      {#if !isFirst}
        <BkButton
          type="outline"
          icon="chevron-left"
          disabled={submitting}
          onclick={() => goTo(activeStep - 1)}
        >
          {prevLabel}
        </BkButton>
      {/if}
    </div>
    <div class="bk-hub-actions">
      {#if actions}
        {@render actions()}
      {/if}
      {#if !isLast}
        <BkButton
          icon="chevron-right"
          disabled={!canProceed || submitting}
          onclick={() => goTo(activeStep + 1)}
        >
          {nextLabel}
        </BkButton>
      {:else if onSubmit}
        <BkButton
          icon="check"
          loading={submitting}
          disabled={!canProceed || submitting}
          onclick={() => onSubmit?.()}
        >
          {submitLabel}
        </BkButton>
      {/if}
    </div>
  </div>
</div>
