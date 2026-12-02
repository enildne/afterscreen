//! Vulkan compute on the Intel GPU: import the capture's DMA-BUF as a buffer, run compute shaders on it.
//! Shaders are written in WGSL and turned into SPIR-V at run time by naga (no external compiler).

pub mod bc7;
pub mod tiler;

use ash::vk;
use std::ffi::CStr;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("vulkan: {0}")]
    Vk(#[from] vk::Result),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, GpuError>;

fn other<T>(m: impl Into<String>) -> Result<T> { Err(GpuError::Other(m.into())) }

/// A buffer; host-visible ones are mapped for the CPU.
pub struct Buffer {
    pub buf: vk::Buffer,
    mem: vk::DeviceMemory,
    pub size: u64,
    ptr: *mut u8,
}

unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

impl Buffer {
    /// The mapped bytes of a host-visible buffer.
    pub fn bytes(&self) -> &[u8] {
        assert!(!self.ptr.is_null(), "buffer is not host-visible");
        unsafe { std::slice::from_raw_parts(self.ptr, self.size as usize) }
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        assert!(!self.ptr.is_null(), "buffer is not host-visible");
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.size as usize) }
    }
    pub fn words(&self) -> &[u32] {
        assert!(!self.ptr.is_null(), "buffer is not host-visible");
        unsafe { std::slice::from_raw_parts(self.ptr as *const u32, self.size as usize / 4) }
    }
    pub fn words_mut(&mut self) -> &mut [u32] {
        assert!(!self.ptr.is_null(), "buffer is not host-visible");
        unsafe { std::slice::from_raw_parts_mut(self.ptr as *mut u32, self.size as usize / 4) }
    }
}

/// A compute pipeline over `nbuf` storage buffers (binding 0..nbuf).
pub struct Pipeline {
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    dsl: vk::DescriptorSetLayout,
    nbuf: u32,
}

pub struct Gpu {
    _entry: ash::Entry,
    instance: ash::Instance,
    phys: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    mem_props: vk::PhysicalDeviceMemoryProperties,
    ext_mem_fd: ash::khr::external_memory_fd::Device,
    cmd_pool: vk::CommandPool,
    desc_pool: vk::DescriptorPool,
    pub name: String,
}

unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

impl Gpu {
    /// Open the Intel GPU (the capture's buffers live in its memory).
    pub fn new_intel() -> Result<Gpu> {
        unsafe {
            let entry = ash::Entry::load().map_err(|e| GpuError::Other(format!("libvulkan: {e}")))?;
            let app = vk::ApplicationInfo::default().api_version(vk::make_api_version(0, 1, 1, 0));
            let instance = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None)?;
            let mut chosen = None;
            for p in instance.enumerate_physical_devices()? {
                let props = instance.get_physical_device_properties(p);
                if props.vendor_id == 0x8086 {
                    let name = CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy().into_owned();
                    chosen = Some((p, name));
                    break;
                }
            }
            let Some((phys, name)) = chosen else { return other("no Intel Vulkan device") };

            let exts = instance.enumerate_device_extension_properties(phys)?;
            let has = |n: &CStr| exts.iter().any(|e| CStr::from_ptr(e.extension_name.as_ptr()) == n);
            for need in [ash::khr::external_memory_fd::NAME, ash::ext::external_memory_dma_buf::NAME, ash::khr::external_memory::NAME] {
                if !has(need) { return other(format!("missing Vulkan extension {}", need.to_string_lossy())); }
            }
            let qfi = instance.get_physical_device_queue_family_properties(phys).iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::COMPUTE)).ok_or_else(|| GpuError::Other("no compute queue".into()))? as u32;
            let prio = [1.0f32];
            let qinfo = [vk::DeviceQueueCreateInfo::default().queue_family_index(qfi).queue_priorities(&prio)];
            let dev_exts = [ash::khr::external_memory::NAME.as_ptr(), ash::khr::external_memory_fd::NAME.as_ptr(), ash::ext::external_memory_dma_buf::NAME.as_ptr()];
            let device = instance.create_device(phys, &vk::DeviceCreateInfo::default().queue_create_infos(&qinfo).enabled_extension_names(&dev_exts), None)?;
            let queue = device.get_device_queue(qfi, 0);
            let mem_props = instance.get_physical_device_memory_properties(phys);
            let ext_mem_fd = ash::khr::external_memory_fd::Device::new(&instance, &device);
            let cmd_pool = device.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(qfi)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None)?;
            let sizes = [vk::DescriptorPoolSize::default().ty(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1024)];
            let desc_pool = device.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET).max_sets(128).pool_sizes(&sizes), None)?;
            Ok(Gpu { _entry: entry, instance, phys, device, queue, mem_props, ext_mem_fd, cmd_pool, desc_pool, name })
        }
    }

    /// Memory types and heaps as (index, flags, heap size in MiB), for choosing buffers by hand.
    pub fn memory_types(&self) -> Vec<(u32, String, u64)> {
        (0..self.mem_props.memory_type_count).map(|i| {
            let t = self.mem_props.memory_types[i as usize];
            (i, format!("{:?}", t.property_flags), self.mem_props.memory_heaps[t.heap_index as usize].size >> 20)
        }).collect()
    }

    fn find_memory(&self, bits: u32, want: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem_props.memory_type_count).find(|&i| bits & (1 << i) != 0
            && self.mem_props.memory_types[i as usize].property_flags.contains(want))
    }

    /// A buffer for compute. `host`: visible and coherent for the CPU (small inputs and results);
    /// otherwise device-local.
    pub fn create_buffer(&self, size: u64, host: bool) -> Result<Buffer> {
        unsafe {
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
            let buf = self.device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE), None)?;
            let reqs = self.device.get_buffer_memory_requirements(buf);
            let want = if host { vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT } else { vk::MemoryPropertyFlags::DEVICE_LOCAL };
            let ty = self.find_memory(reqs.memory_type_bits, want)
                .or_else(|| self.find_memory(reqs.memory_type_bits, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT))
                .ok_or_else(|| GpuError::Other("no suitable memory type".into()))?;
            let mem = self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(reqs.size).memory_type_index(ty), None)?;
            self.device.bind_buffer_memory(buf, mem, 0)?;
            let host_visible = self.mem_props.memory_types[ty as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE);
            let ptr = if host_visible || host {
                self.device.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())? as *mut u8
            } else { std::ptr::null_mut() };
            Ok(Buffer { buf, mem, size, ptr })
        }
    }

    /// A buffer in a chosen memory type (see `memory_types`), for experiments.
    pub fn create_buffer_in(&self, size: u64, memory_type: u32) -> Result<Buffer> {
        unsafe {
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
            let buf = self.device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE), None)?;
            let reqs = self.device.get_buffer_memory_requirements(buf);
            if reqs.memory_type_bits & (1 << memory_type) == 0 { return other(format!("memory type {memory_type} not allowed for a buffer")); }
            let mem = self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(reqs.size).memory_type_index(memory_type), None)?;
            self.device.bind_buffer_memory(buf, mem, 0)?;
            let visible = self.mem_props.memory_types[memory_type as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE);
            let ptr = if visible { self.device.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())? as *mut u8 } else { std::ptr::null_mut() };
            Ok(Buffer { buf, mem, size, ptr })
        }
    }

    /// A buffer the GPU writes and the CPU reads directly: cached, host-visible memory (an integrated GPU
    /// shares system memory, so no read-back copy is needed).
    pub fn create_cached_buffer(&self, size: u64) -> Result<Buffer> {
        unsafe {
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
            let buf = self.device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE), None)?;
            let reqs = self.device.get_buffer_memory_requirements(buf);
            let want = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT | vk::MemoryPropertyFlags::HOST_CACHED;
            let ty = self.find_memory(reqs.memory_type_bits, want)
                .ok_or_else(|| GpuError::Other("no cached host-visible memory type".into()))?;
            let mem = self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(reqs.size).memory_type_index(ty), None)?;
            self.device.bind_buffer_memory(buf, mem, 0)?;
            let ptr = self.device.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())? as *mut u8;
            Ok(Buffer { buf, mem, size, ptr })
        }
    }

    /// Import a DMA-BUF as a storage buffer. The fd is duplicated: the caller keeps its own.
    pub fn import_dmabuf(&self, fd: i32, size: u64) -> Result<Buffer> {
        unsafe {
            let own = libc::dup(fd);
            if own < 0 { return other("dup failed"); }
            let mut ext = vk::ExternalMemoryBufferCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC;
            let buf = self.device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage)
                .sharing_mode(vk::SharingMode::EXCLUSIVE).push_next(&mut ext), None).inspect_err(|_| { libc::close(own); })?;
            let reqs = self.device.get_buffer_memory_requirements(buf);
            let mut props = vk::MemoryFdPropertiesKHR::default();
            self.ext_mem_fd.get_memory_fd_properties(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT, own, &mut props)
                .inspect_err(|_| { libc::close(own); })?;
            let bits = reqs.memory_type_bits & props.memory_type_bits;
            let Some(ty) = (0..self.mem_props.memory_type_count).find(|&i| bits & (1 << i) != 0) else {
                libc::close(own);
                return other(format!("no memory type for the DMA-BUF (buffer {:#x}, fd {:#x})", reqs.memory_type_bits, props.memory_type_bits));
            };
            let mut import = vk::ImportMemoryFdInfoKHR::default().handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT).fd(own);
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(buf);
            let mem = self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(reqs.size.max(size))
                .memory_type_index(ty).push_next(&mut import).push_next(&mut dedicated), None)
                .inspect_err(|_| { libc::close(own); })?; // on success Vulkan owns the fd
            self.device.bind_buffer_memory(buf, mem, 0)?;
            Ok(Buffer { buf, mem, size, ptr: std::ptr::null_mut() })
        }
    }

    pub fn free_buffer(&self, b: Buffer) {
        unsafe {
            self.device.destroy_buffer(b.buf, None);
            self.device.free_memory(b.mem, None);
        }
    }

    /// Compile WGSL (entry point `main`, storage buffers at `@group(0) @binding(0..nbuf)`) into a pipeline.
    pub fn pipeline(&self, wgsl: &str, nbuf: u32) -> Result<Pipeline> {
        let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| GpuError::Other(format!("wgsl: {}", e.emit_to_string(wgsl))))?;
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module).map_err(|e| GpuError::Other(format!("wgsl validation: {e:?}")))?;
        let opts = naga::back::spv::Options { lang_version: (1, 3), ..Default::default() };
        let pipe_opts = naga::back::spv::PipelineOptions { shader_stage: naga::ShaderStage::Compute, entry_point: "main".into() };
        let spv = naga::back::spv::write_vec(&module, &info, &opts, Some(&pipe_opts)).map_err(|e| GpuError::Other(format!("spirv: {e:?}")))?;
        unsafe {
            let sm = self.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spv), None)?;
            let bindings: Vec<_> = (0..nbuf).map(|i| vk::DescriptorSetLayoutBinding::default().binding(i)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)).collect();
            let dsl = self.device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)?;
            let layouts = [dsl];
            let layout = self.device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None)?;
            let stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(sm).name(c"main");
            let pipeline = self.device.create_compute_pipelines(vk::PipelineCache::null(),
                &[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)], None).map_err(|e| e.1)?[0];
            self.device.destroy_shader_module(sm, None);
            Ok(Pipeline { pipeline, layout, dsl, nbuf })
        }
    }

    /// Start recording a batch of commands; `Batch::submit` runs them and waits.
    pub fn batch(&self) -> Result<Batch<'_>> {
        unsafe {
            let cb = self.device.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(self.cmd_pool)
                .level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))?[0];
            self.device.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            Ok(Batch { gpu: self, cb, sets: Vec::new() })
        }
    }
}

/// Commands recorded in order, with a full barrier between each (simple and enough here).
pub struct Batch<'a> {
    gpu: &'a Gpu,
    cb: vk::CommandBuffer,
    sets: Vec<vk::DescriptorSet>,
}

impl Batch<'_> {
    fn barrier(&self) {
        let b = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::SHADER_WRITE | vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_READ)
            .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE | vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)];
        unsafe {
            self.gpu.device.cmd_pipeline_barrier(self.cb, vk::PipelineStageFlags::ALL_COMMANDS, vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(), &b, &[], &[]);
        }
    }

    pub fn dispatch(&mut self, p: &Pipeline, bufs: &[&Buffer], groups: [u32; 3]) -> Result<()> {
        assert_eq!(bufs.len() as u32, p.nbuf, "buffer count differs from the pipeline's");
        unsafe {
            let layouts = [p.dsl];
            let set = self.gpu.device.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.gpu.desc_pool).set_layouts(&layouts))?[0];
            self.sets.push(set);
            let infos: Vec<[vk::DescriptorBufferInfo; 1]> = bufs.iter().map(|b| [vk::DescriptorBufferInfo::default().buffer(b.buf).range(vk::WHOLE_SIZE)]).collect();
            let writes: Vec<_> = infos.iter().enumerate().map(|(i, inf)| vk::WriteDescriptorSet::default().dst_set(set)
                .dst_binding(i as u32).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(inf)).collect();
            self.gpu.device.update_descriptor_sets(&writes, &[]);
            self.gpu.device.cmd_bind_pipeline(self.cb, vk::PipelineBindPoint::COMPUTE, p.pipeline);
            self.gpu.device.cmd_bind_descriptor_sets(self.cb, vk::PipelineBindPoint::COMPUTE, p.layout, 0, &[set], &[]);
            self.gpu.device.cmd_dispatch(self.cb, groups[0], groups[1], groups[2]);
        }
        self.barrier();
        Ok(())
    }

    pub fn copy(&mut self, src: &Buffer, dst: &Buffer, size: u64) {
        let r = [vk::BufferCopy::default().size(size)];
        unsafe { self.gpu.device.cmd_copy_buffer(self.cb, src.buf, dst.buf, &r); }
        self.barrier();
    }

    /// Zero a range (a counter, flags) before a dispatch.
    pub fn fill(&mut self, dst: &Buffer, size: u64, value: u32) {
        unsafe { self.gpu.device.cmd_fill_buffer(self.cb, dst.buf, 0, size, value); }
        self.barrier();
    }

    pub fn submit(self) -> Result<()> {
        unsafe {
            let d = &self.gpu.device;
            d.end_command_buffer(self.cb)?;
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None)?;
            let cbs = [self.cb];
            let r = d.queue_submit(self.gpu.queue, &[vk::SubmitInfo::default().command_buffers(&cbs)], fence)
                .and_then(|_| d.wait_for_fences(&[fence], true, 5_000_000_000));
            d.destroy_fence(fence, None);
            d.free_command_buffers(self.gpu.cmd_pool, &cbs);
            if !self.sets.is_empty() { let _ = d.free_descriptor_sets(self.gpu.desc_pool, &self.sets); }
            r.map_err(GpuError::Vk)
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.device.destroy_descriptor_pool(self.desc_pool, None);
            self.device.destroy_command_pool(self.cmd_pool, None);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
        let _ = self.phys;
    }
}
