import type { AccountGroup } from '@/api'
import { computed, watch } from 'vue'
import { useApiKeyCatalog } from '@/composables/useApiKeyCatalog'

export function useGroupKeyNames(group: () => AccountGroup | null) {
  const { keys, loadKeys, invalidate } = useApiKeyCatalog()
  const referencedKeyNames = computed(() => keys.value.map(key => key.name || key.prefix))

  watch(group, (group) => {
    if (group?.clientKeyCount)
      void loadKeys(group.id)
    else
      invalidate()
  }, { immediate: true })

  return referencedKeyNames
}
