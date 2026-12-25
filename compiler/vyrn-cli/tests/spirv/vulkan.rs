//! A Vulkan host for one compute dispatch, over the host contract `vyrn_codegen::spirv` states.

use ash::{vk, Device, Entry, Instance};
use std::ffi::CString;
use vyrn_codegen::spirv::FloatControls;

/// The Vulkan loader and its devices.
pub struct Vulkan {
    _entry: Entry,
    instance: Instance,
}

/// A device that runs every kernel, open for dispatches.
pub struct Gpu {
    pub name: String,
    pub floats: FloatControls,
    device: Device,
    memory: vk::PhysicalDeviceMemoryProperties,
    queue: vk::Queue,
    family: u32,
}

impl Vulkan {
    /// `None` where the machine has no Vulkan loader.
    pub fn load() -> Option<Vulkan> {
        // SAFETY: the loader is the system's own library, and it stays loaded with `_entry`.
        let entry = unsafe { Entry::load() }.ok()?;
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
        let info = vk::InstanceCreateInfo::default().application_info(&app);
        // SAFETY: `info` names no layer or extension and outlives the call.
        let instance = unsafe { entry.create_instance(&info, None) }.expect("a Vulkan instance");
        Some(Vulkan {
            _entry: entry,
            instance,
        })
    }

    /// Each device: opened, or its name and what it lacks.
    pub fn devices(&self) -> Vec<Result<Gpu, String>> {
        // SAFETY: `self.instance` is live.
        let all = unsafe { self.instance.enumerate_physical_devices() }.expect("the devices");
        all.into_iter().map(|d| self.open(d)).collect()
    }

    fn open(&self, physical: vk::PhysicalDevice) -> Result<Gpu, String> {
        let i = &self.instance;
        // SAFETY: `physical` is one of the live instance's devices, and each struct passed
        // outlives its call.
        unsafe {
            let props = i.get_physical_device_properties(physical);
            let name = (props.device_name_as_c_str()).map_or("?".into(), |n| n.to_string_lossy());
            if props.api_version < vk::API_VERSION_1_2 {
                return Err(format!("{name}: no Vulkan 1.2"));
            }
            let mut v11 = vk::PhysicalDeviceVulkan11Features::default();
            let mut v12 = vk::PhysicalDeviceVulkan12Features::default();
            let mut all = vk::PhysicalDeviceFeatures2::default()
                .push_next(&mut v11)
                .push_next(&mut v12);
            i.get_physical_device_features2(physical, &mut all);
            let int64 = all.features.shader_int64;
            let mut p12 = vk::PhysicalDeviceVulkan12Properties::default();
            let mut offers = vk::PhysicalDeviceProperties2::default().push_next(&mut p12);
            i.get_physical_device_properties2(physical, &mut offers);
            let floats = FloatControls {
                subnormals: p12.shader_denorm_preserve_float32 == vk::TRUE,
                round_to_even: p12.shader_rounding_mode_rte_float32 == vk::TRUE,
                signed_zero_inf_nan: p12.shader_signed_zero_inf_nan_preserve_float32 == vk::TRUE,
            };
            for (has, what) in [
                (int64, "shaderInt64"),
                (v11.storage_buffer16_bit_access, "storageBuffer16BitAccess"),
                (v12.storage_buffer8_bit_access, "storageBuffer8BitAccess"),
            ] {
                if has == vk::FALSE {
                    return Err(format!("{name}: no {what}"));
                }
            }
            let family = i
                .get_physical_device_queue_family_properties(physical)
                .iter()
                .position(|f| f.queue_flags.contains(vk::QueueFlags::COMPUTE))
                .ok_or(format!("{name}: no compute queue"))? as u32;
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&[1.0])];
            let base = vk::PhysicalDeviceFeatures::default().shader_int64(true);
            let mut v11 =
                vk::PhysicalDeviceVulkan11Features::default().storage_buffer16_bit_access(true);
            let mut v12 =
                vk::PhysicalDeviceVulkan12Features::default().storage_buffer8_bit_access(true);
            let info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_features(&base)
                .push_next(&mut v11)
                .push_next(&mut v12);
            let device =
                (i.create_device(physical, &info, None)).map_err(|e| format!("{name}: {e}"))?;
            Ok(Gpu {
                name: name.into(),
                floats,
                memory: i.get_physical_device_memory_properties(physical),
                queue: device.get_device_queue(family, 0),
                family,
                device,
            })
        }
    }
}

impl Gpu {
    /// Runs `groups` groups of `entry` with `buffers` bound in order, each written back.
    pub fn dispatch(&self, spirv: &[u32], entry: &str, buffers: &mut [Vec<u8>], groups: u32) {
        let d = &self.device;
        let count = buffers.len() as u32;
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        // SAFETY: every handle comes from `d` and is destroyed once, after the queue is idle; each
        // mapping covers the buffer it copies; the dispatch binds a buffer to every binding of
        // the module.
        unsafe {
            let mut made = Vec::new();
            for bytes in buffers.iter() {
                // Vulkan has no empty buffer; the slots carry each array's length.
                let size = bytes.len().max(4) as u64;
                let info = vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(vk::BufferUsageFlags::STORAGE_BUFFER);
                let buffer = d.create_buffer(&info, None).unwrap();
                let needs = d.get_buffer_memory_requirements(buffer);
                let kind = (0..self.memory.memory_type_count)
                    .find(|&k| {
                        needs.memory_type_bits >> k & 1 == 1
                            && (self.memory.memory_types[k as usize].property_flags).contains(host)
                    })
                    .expect("memory the host sees");
                let info = vk::MemoryAllocateInfo::default()
                    .allocation_size(needs.size)
                    .memory_type_index(kind);
                let memory = d.allocate_memory(&info, None).unwrap();
                d.bind_buffer_memory(buffer, memory, 0).unwrap();
                let at = d.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty());
                let at = at.unwrap().cast::<u8>();
                at.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
                made.push((buffer, memory, at));
            }
            let bindings: Vec<_> = (0..count)
                .map(|b| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(b)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::COMPUTE)
                })
                .collect();
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            let sets = [d.create_descriptor_set_layout(&info, None).unwrap()];
            let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&sets);
            let layout = d.create_pipeline_layout(&info, None).unwrap();
            let info = vk::ShaderModuleCreateInfo::default().code(spirv);
            let module = d.create_shader_module(&info, None).unwrap();
            let entry = CString::new(entry).unwrap();
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(&entry);
            let info = [vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(layout)];
            let pipeline = d
                .create_compute_pipelines(vk::PipelineCache::null(), &info, None)
                .unwrap()[0];

            let sizes = [vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(count)];
            let info = vk::DescriptorPoolCreateInfo::default()
                .max_sets(1)
                .pool_sizes(&sizes);
            let pool = d.create_descriptor_pool(&info, None).unwrap();
            let info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool)
                .set_layouts(&sets);
            let set = d.allocate_descriptor_sets(&info).unwrap()[0];
            let whole: Vec<_> = (made.iter())
                .map(|m| {
                    [vk::DescriptorBufferInfo::default()
                        .buffer(m.0)
                        .range(vk::WHOLE_SIZE)]
                })
                .collect();
            let writes: Vec<_> = (0..count)
                .zip(&whole)
                .map(|(b, info)| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(b)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .buffer_info(info)
                })
                .collect();
            d.update_descriptor_sets(&writes, &[]);

            let info = vk::CommandPoolCreateInfo::default().queue_family_index(self.family);
            let commands = d.create_command_pool(&info, None).unwrap();
            let info = vk::CommandBufferAllocateInfo::default()
                .command_pool(commands)
                .command_buffer_count(1);
            let run = d.allocate_command_buffers(&info).unwrap();
            let c = run[0];
            d.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default())
                .unwrap();
            let point = vk::PipelineBindPoint::COMPUTE;
            d.cmd_bind_pipeline(c, point, pipeline);
            d.cmd_bind_descriptor_sets(c, point, layout, 0, &[set], &[]);
            d.cmd_dispatch(c, groups, 1, 1);
            let seen = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            let (from, to) = (
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::HOST,
            );
            d.cmd_pipeline_barrier(c, from, to, vk::DependencyFlags::empty(), &seen, &[], &[]);
            d.end_command_buffer(c).unwrap();
            let submit = [vk::SubmitInfo::default().command_buffers(&run)];
            d.queue_submit(self.queue, &submit, vk::Fence::null())
                .unwrap();
            d.queue_wait_idle(self.queue).unwrap();

            for (bytes, (buffer, memory, at)) in buffers.iter_mut().zip(made) {
                at.copy_to_nonoverlapping(bytes.as_mut_ptr(), bytes.len());
                d.destroy_buffer(buffer, None);
                d.free_memory(memory, None);
            }
            d.destroy_command_pool(commands, None);
            d.destroy_descriptor_pool(pool, None);
            d.destroy_pipeline(pipeline, None);
            d.destroy_shader_module(module, None);
            d.destroy_pipeline_layout(layout, None);
            d.destroy_descriptor_set_layout(sets[0], None);
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: `dispatch` leaves the queue idle and destroys what it made.
        unsafe { self.device.destroy_device(None) }
    }
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        // SAFETY: a test drops every `Gpu` of this instance first.
        unsafe { self.instance.destroy_instance(None) }
    }
}
