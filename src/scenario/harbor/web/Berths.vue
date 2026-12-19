<script setup lang="ts">
import { computed, ref } from 'vue';
import type { Berth } from './app';

const props = defineProps<{ day: string; berths: Berth[] }>();
const least = ref(6);

// TODO: ask the port office for the draught of the ship
const fitting = computed(() => props.berths.filter((berth) => berth.depth >= least.value));
</script>

<template>
    <section class="berths" :aria-label="`Free berths on ${day}`">
        <label>
            At least
            <input v-model.number="least" type="number" min="1" step="0.5" /> m
        </label>
        <ul>
            <li v-for="berth in fitting" :key="berth.number">
                <strong>{{ berth.number }}</strong> {{ berth.depth.toFixed(1) }} m
            </li>
        </ul>
    </section>
</template>

<style lang="scss" scoped>
.berths {
    display: grid;
    gap: 0.75rem;

    li:hover {
        text-decoration: underline;
    }
}
</style>
