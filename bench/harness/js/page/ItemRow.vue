<script setup>
defineProps(["item"]);

function stateOf(left) {
  return left === 0 ? "gone" : "there";
}

function linkOf(id) {
  return `/items/${id}`;
}
</script>

<template>
<tr :class="stateOf(item.left)" :data-key="item.id">
    <td>{{ item.id }}</td>
    <td><a :href="linkOf(item.id)">{{ item.name }}</a></td>
    <td v-if="item.left == 0">sold out</td>
    <td v-else>{{ item.left }} left</td>
</tr>
</template>
