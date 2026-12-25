<script setup lang="ts">
import { ZPopover } from '@codex-proxy/ui'

defineProps<{ accountId: string, name: string }>()
</script>

<template>
  <ZPopover :trigger="['hover', 'click']" placement="top" role="tooltip" class="min-w-0 max-w-full" :show-after="240">
    <template #reference="{ open, id }">
      <button
        type="button"
        class="inline-flex min-w-0 max-w-full cursor-default touch-manipulation items-center rounded-z-sm border-0 bg-transparent p-0 text-left text-inherit outline-none focus-visible:ring-2 focus-visible:ring-z-control-outline"
        :aria-describedby="open ? id : undefined"
      >
        <span class="min-w-0 truncate">{{ name }}</span>
      </button>
    </template>
    <div class="max-w-72 px-3 py-2 text-z-xs wrap-anywhere">
      {{ name }}
      <div v-if="name !== accountId" class="mt-1 font-mono text-z-text-secondary">
        {{ accountId }}
      </div>
    </div>
  </ZPopover>
</template>
