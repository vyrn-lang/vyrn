<script setup>
import ItemRow from "./ItemRow.vue";
defineProps(["title", "items"]);
</script>

<template>
<section class="stock">
    <h1>{{ title }}</h1>
    <table>
        <tbody>
            <ItemRow v-for="item in items" :key="item.id" :item="item"/>
        </tbody>
    </table>
</section>
</template>
