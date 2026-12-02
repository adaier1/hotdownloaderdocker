<template>
    <div class="stepper" :class="{ 'is-disabled': disabled }">
        <button type="button" class="stepper-btn" :disabled="disabled || modelValue <= min"
            @click="bump(-1)">−</button>
        <input class="stepper-input" type="text" inputmode="numeric" :value="draft" :disabled="disabled"
            @input="onInput" @blur="commit" @keydown.enter="commit" />
        <button type="button" class="stepper-btn" :disabled="disabled || modelValue >= max"
            @click="bump(1)">+</button>
    </div>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'

/**
 * 数字步进器：减号、数字、加号横排，数字居中。
 *
 * naive-ui 的 n-input-number 把加减按钮竖着挤在右侧，数字贴着左边，
 * 这里换成三段等宽的布局，数字正好在两个按钮中间。
 */
const props = withDefaults(
    defineProps<{
        modelValue: number
        min: number
        max: number
        step?: number
        disabled?: boolean
    }>(),
    { step: 1, disabled: false },
)

const emit = defineEmits<{ (event: 'update:modelValue', value: number): void }>()

const draft = ref(String(props.modelValue))

watch(
    () => props.modelValue,
    (value) => {
        draft.value = String(value)
    },
)

function clamp(value: number): number {
    return Math.min(props.max, Math.max(props.min, Math.round(value)))
}

/** 输入框里可能是草稿值，加减之前先按草稿算。 */
function current(): number {
    const parsed = Number.parseInt(draft.value, 10)
    return Number.isNaN(parsed) ? props.modelValue : clamp(parsed)
}

function bump(direction: number) {
    const next = clamp(current() + direction * props.step)
    draft.value = String(next)
    if (next !== props.modelValue) emit('update:modelValue', next)
}

function onInput(event: Event) {
    draft.value = (event.target as HTMLInputElement).value
}

function commit() {
    const parsed = Number.parseInt(draft.value, 10)
    const next = Number.isNaN(parsed) ? props.modelValue : clamp(parsed)
    draft.value = String(next)
    if (next !== props.modelValue) emit('update:modelValue', next)
}
</script>

<style scoped>
/* 整体沿用顶部导航那种「浅底胶囊 + 内部圆角块」的样式。 */
.stepper {
    display: inline-flex;
    gap: 2px;
    align-items: center;
    height: 30px;
    padding: 3px;
    background: var(--bg);
    border-radius: 10px;
}

.stepper.is-disabled {
    opacity: 0.55;
}

.stepper-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    font-family: inherit;
    font-size: 13px;
    line-height: 1;
    color: var(--text-secondary);
    cursor: pointer;
    background: transparent;
    border: none;
    border-radius: 7px;
    transition: color var(--transition), background var(--transition), box-shadow var(--transition);
}

.stepper-btn:hover:not(:disabled) {
    color: var(--text);
    background: var(--surface);
    box-shadow: var(--shadow-sm);
}

.stepper-btn:disabled {
    color: var(--text-tertiary, var(--text-secondary));
    cursor: not-allowed;
    opacity: 0.45;
}

.stepper-input {
    width: 46px;
    height: 24px;
    padding: 0;
    font-family: inherit;
    font-size: 12.5px;
    color: var(--text);
    text-align: center;
    background: transparent;
    border: none;
    border-radius: 7px;
    outline: none;
}

.stepper-input:focus {
    background: var(--surface);
    box-shadow: var(--shadow-sm);
}

.stepper-input:disabled {
    cursor: not-allowed;
}
</style>
