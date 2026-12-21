<template>
  <main class="item-packs-page">
    <h3>{{t(mode==='import'?'item_packs.import':'item_packs.export')}}</h3>
    <p class="muted">{{t('item_packs.scope')}}</p>
    <p v-if="error" role="alert" class="pack-error notice">{{error}}</p>
    <p v-if="message" role="status" class="notice success-notice">{{message}}</p>
    <div v-if="busy || progress?.stage==='done'" class="progress-box" role="status" aria-live="polite">
      <div class="pack-controls"><strong>{{stageLabel}}</strong><span v-if="busy">{{t('item_packs.elapsed',{seconds:elapsed})}}</span></div>
      <template v-if="operation==='import'||operation==='retry'">
        <progress :value="completedStages" :max="stageGroups.length" :aria-label="t('item_packs.overall_progress')"></progress>
        <small>{{t('item_packs.stages_completed',{current:completedStages,total:stageGroups.length})}}</small>
        <div class="stage-list">
          <div v-for="(step,i) in stageGroups" :key="step" :class="{active:i===completedStages&&busy,finished:i<completedStages}">
            <span aria-hidden="true">{{i<completedStages?'✓':i===completedStages&&busy?'●':'○'}}</span> {{stageText(step)}}
          </div>
        </div>
      </template>
      <template v-if="busy">
        <span v-if="progress?.name" class="remote-source">{{progress.name}}</span>
        <span v-if="progress?.detail_name" class="remote-source">{{detailText}}: {{progress.detail_name}}</span>
        <span v-if="progress?.phase" class="remote-source">{{phaseText}} <span v-if="progress.host">— {{progress.host}}</span></span>
        <template v-if="progress?.stage==='downloading'&&progress.phase==='receiving'">
          <progress v-if="progress.total_bytes" :value="progress.received_bytes||0" :max="progress.total_bytes"></progress>
          <progress v-else></progress>
          <small>{{formatBytes(progress.received_bytes||0)}}<span v-if="progress.total_bytes"> / {{formatBytes(progress.total_bytes)}}</span></small>
        </template>
        <progress v-else-if="progress && progress.total>0" :value="progress.current" :max="progress.total"></progress>
        <progress v-else></progress>
        <small v-if="progress && progress.total>0">{{progress.stage==='uploading'?t('item_packs.upload_bytes',{current:formatBytes(progress.current),total:formatBytes(progress.total)}):t('item_packs.stage_count',{current:progress.current,total:progress.total})}}</small>
        <small v-if="pollProblem" class="pack-warning">{{t('item_packs.progress_unavailable')}}</small>
        <button v-if="mode==='import'&&serverReady" type="button" :disabled="!canCancel" @click="cancelImport">{{t('item_packs.cancel_import')}}</button>
      </template>
    </div>
    <section v-if="mode==='export'">
      <fieldset :disabled="busy || loading">
        <legend>{{t('item_packs.selection')}} ({{picked.size}})</legend>
        <div class="pack-controls">
          <button type="button" @click="selectPage(true)">{{t('item_packs.select_page')}}</button>
          <button type="button" @click="picked=new Map()">{{t('item_packs.clear')}}</button>
          <button type="button" :disabled="page<=1" @click="loadPage(page-1)">←</button>
          <span>{{page}} / {{lastPage}}</span>
          <button type="button" :disabled="page>=lastPage" @click="loadPage(page+1)">→</button>
        </div>
        <div class="export-items">
          <label v-for="item in pageItems" :key="item.payload.id">
            <input type="checkbox" :checked="picked.has(item.payload.id)" @change="toggle(item.payload.id,item.payload.title,$event)" />
            {{item.payload.title}}
          </label>
        </div>
        <details v-if="picked.size"><summary>{{t('item_packs.selection')}} ({{picked.size}})</summary>
          <div v-for="[id,title] in picked" :key="id" class="pack-controls">
            <span>{{title}}</span><button type="button" @click="unpick(id)">{{t('common.delete')}}</button>
          </div>
        </details>
        <div class="pack-options">
          <label v-for="opt in optionKeys" :key="opt"><input v-model="exportOptions[opt]" type="checkbox" /> {{optionLabel(opt)}}</label>
        </div>
        <button type="button" :disabled="!picked.size" @click="exportPack">{{t('packs.download')}}</button>
      </fieldset>
    </section>
    <section v-else class="import-wizard">
      <nav class="wizard-steps" :aria-label="t('item_packs.wizard_title')">
        <button v-for="(step,i) in wizardSteps" :key="step" type="button" :disabled="busy || i+1>wizardReach" :aria-current="wizardStep===i+1?'step':undefined" :class="{current:wizardStep===i+1,passed:wizardStep>i+1}" @click="goStep(i+1)">
          <span class="step-number">{{wizardStep>i+1?'✓':i+1}}</span><span>{{t(step)}}</span>
        </button>
      </nav>
      <div v-if="wizardStep===1" class="wizard-content">
        <h4>{{t('item_packs.step_archive')}}</h4>
        <p class="muted">{{t('item_packs.archive_hint')}}</p>
        <label class="upload-zone">
          <span class="upload-symbol" aria-hidden="true">↑</span>
          <strong>{{file?.name||t('item_packs.choose_archive')}}</strong>
          <small>{{file?formatBytes(file.size):t('item_packs.archive')}}</small>
          <input :key="fileInputKey" type="file" accept=".zip,application/zip" :disabled="busy" @change="choose" />
        </label>
        <div class="wizard-actions"><span></span><button class="primary-action" type="button" :disabled="busy||!file" @click="inspect">{{t('item_packs.read_archive')}} →</button></div>
      </div>
      <div v-else-if="wizardStep===2 && preview" class="wizard-content">
        <h4>{{t('item_packs.step_contents')}}</h4>
        <p class="muted">{{t('item_packs.contents_hint')}}</p>
        <div class="section-heading">
          <strong>{{t('item_packs.selection')}} — {{selectedCount}} / {{rows.length}}</strong>
          <div class="pack-controls"><button class="quiet-action" type="button" :disabled="busy" @click="setAll(true)">{{t('item_packs.select_all')}}</button><button class="quiet-action" type="button" :disabled="busy" @click="setAll(false)">{{t('item_packs.clear')}}</button></div>
        </div>
        <div class="product-list">
          <div v-for="(row,index) in rows" :key="index" class="product-row">
            <label class="product-title"><input v-model="row.selected" type="checkbox" :disabled="busy" @change="confirmed=false" /><span><strong>{{archiveCard(index+1)}} · {{row.item.title}}</strong><small class="muted">{{row.item.category_path.join(' / ')||t('item_packs.no_category')}}</small></span></label>
            <small class="muted">{{t('item_packs.media_count',{images:row.item.images.length,files:row.item.files.length,properties:row.item.properties.length})}}</small>
            <details class="product-details"><summary>{{t('item_packs.details')}}</summary>
              <p v-if="row.item.vendor">{{t('item_packs.vendor')}}: {{row.item.vendor}}</p>
              <p v-if="row.item.vendor_logo">{{t('item_packs.vendor_logo')}}: {{row.item.vendor_logo.name}}</p>
              <div v-for="prop in row.item.properties" :key="prop.name" class="property-line"><span>{{prop.name}}</span><strong>{{prop.values.join('; ')}}</strong></div>
              <div v-for="(asset,i) in row.item.images" :key="'img'+i">{{t('item_packs.images')}}: {{asset.name}}</div>
              <div v-for="(asset,i) in row.item.files" :key="'file'+i">{{t('item_packs.files')}}: {{asset.name}}</div>
            </details>
          </div>
        </div>
        <div v-for="section in duplicateSections" :key="section.kind" class="subpanel duplicate-panel">
          <h4>{{section.title}} ({{section.groups.length}})</h4>
          <p class="muted">{{section.hint}}</p>
          <div class="duplicate-columns"><span>{{t('item_packs.source')}}</span><span>{{section.column}}</span><span>{{t('item_packs.duplicate')}}</span></div>
          <div v-for="g in section.groups" :key="g.index" class="duplicate-row">
            <strong>{{archiveCard(g.index+1)}} · {{rows[g.index]?.item.title}}</strong>
            <div class="duplicate-local">
              <select v-if="g.candidates.length>1" :disabled="busy" :value="duplicateCandidate(g)?.id" :aria-label="section.column" @change="chooseDuplicate(g,Number(($event.target as HTMLSelectElement).value))">
                <option v-for="c in g.candidates" :key="c.id" :value="c.id">{{duplicateLabel(c)}}</option>
              </select>
              <span v-else>{{duplicateCandidate(g) ? duplicateLabel(duplicateCandidate(g)!) : '—'}}</span>
              <small v-if="duplicateCandidate(g)?.conflicts.length" class="pack-warning">{{t('item_packs.duplicate_conflict')}}</small>
              <details v-if="duplicateCandidate(g)?.conflicts.length"><summary>{{t('item_packs.details')}}</summary>
                <div v-for="(c,i) in duplicateCandidate(g)?.conflicts" :key="i" class="duplicate-conflict">
                  <strong>{{c.name==='vendor'?t('item_packs.vendor'):c.name}}</strong>
                  <span>{{targetOrigin(g)}}: {{c.existing.join('; ')}} {{c.existing_unit||''}}</span>
                  <span>{{archiveCard(g.index+1)}}: {{c.incoming.join('; ')}} {{c.incoming_unit||''}}</span>
                  <select v-if="c.can_replace&&c.source_name" :disabled="busy||!activeTarget(g.index)||!importOptions.properties" :value="conflictChoices[g.index]?.[c.source_name]?'incoming':'keep'" :aria-label="c.name" @change="resolveConflict(g.index,c.source_name!,c.existing,($event.target as HTMLSelectElement).value==='incoming')">
                    <option value="keep">{{t('item_packs.keep_from',{card:targetOrigin(g)})}}</option><option value="incoming">{{t('item_packs.take_from',{card:archiveCard(g.index+1)})}}</option>
                  </select>
                  <small v-else class="muted">{{t('item_packs.fixed_from',{card:targetOrigin(g)})}}</small>
                </div>
              </details>
            </div>
            <label class="check-line"><input type="checkbox" :disabled="busy" :checked="!!activeTarget(g.index)" @change="toggleDuplicate(g,($event.target as HTMLInputElement).checked)" /> {{t('item_packs.duplicate')}}</label>
          </div>
        </div>
        <h4>{{t('item_packs.include_data')}}</h4>
        <div class="option-grid">
          <label v-for="opt in importOptionKeys" :key="opt"><input v-model="importOptions[opt]" :disabled="busy" type="checkbox" @change="confirmed=false" /><span>{{optionLabel(opt)}}</span></label>
        </div>
        <div v-if="remoteAssets.length" class="subpanel">
          <strong>{{t('item_packs.remote_title')}} · {{remoteAssets.length}}</strong>
          <label class="check-line"><input v-model="downloadRemote" :disabled="busy" type="checkbox" @change="confirmed=false" /> {{t('item_packs.remote_download')}}</label>
          <label class="check-line"><input v-model="skipUnavailable" type="checkbox" :disabled="busy||!downloadRemote" @change="confirmed=false" /> {{t('item_packs.remote_skip')}}</label>
          <details class="remote-sources"><summary>{{t('item_packs.remote_sources')}}</summary>
            <div class="remote-source-list">
              <div class="remote-source-columns"><span>{{t('item_packs.source_file_name')}}</span><span>{{t('item_packs.source_address')}}</span></div>
              <div v-for="asset in remoteAssets" :key="asset.url" class="remote-source-row">
                <div class="remote-source-names"><strong v-for="name in asset.names" :key="name">{{name}}</strong></div>
                <span class="remote-source-address">{{asset.url}}</span>
              </div>
            </div>
          </details>
        </div>
        <div class="wizard-actions"><button type="button" :disabled="busy" @click="goStep(1)">← {{t('item_packs.back')}}</button><button class="primary-action" type="button" :disabled="busy||!selectedCount" @click="goStep(3)">{{t('item_packs.next')}} →</button></div>
      </div>
      <div v-else-if="wizardStep===3 && preview" class="wizard-content">
        <h4>{{t('item_packs.step_mapping')}}</h4>
        <p class="muted">{{t('item_packs.mapping_intro')}}</p>
        <div class="mapping-section">
          <div class="section-heading"><h4>{{t('item_packs.categories')}}</h4><label class="check-line"><input v-model="createCategories" :disabled="busy" type="checkbox" @change="confirmed=false" /> {{t('item_packs.create_categories')}}</label></div>
          <p class="muted">{{t('item_packs.category_hint')}}</p>
          <div class="category-tree">
            <div class="tree-columns"><span>{{t('item_packs.source')}}</span><span>{{t('item_packs.destination')}}</span><span></span></div>
            <template v-for="group in visibleGroups" :key="group.key">
              <div class="tree-row group-row">
                <div class="tree-source" :style="{paddingInlineStart:Math.max(0,Math.min(group.path.length-1,12))*16+'px'}">
                  <button class="tree-toggle" type="button" :aria-expanded="!collapsedGroups.has(group.key)" :aria-label="group.path.at(-1)||t('item_packs.no_category')" @click="toggleGroup(group.key)">{{collapsedGroups.has(group.key)?'▸':'▾'}}</button>
                  <span class="folder-symbol" aria-hidden="true">▰</span><strong>{{group.path.at(-1)||t('item_packs.no_category')}}</strong><small class="count">{{group.indices.filter(i=>rows[i]?.selected).length}}</small>
                </div>
                <span class="tree-target"><span v-if="groupTarget(group)===null" class="muted">{{t('item_packs.various_categories')}}</span><span v-else>{{pathLabel(groupTarget(group)!)}}</span></span>
                <button class="quiet-action edit-action" type="button" :disabled="busy" @click="openCategory(group)">{{t('item_packs.change')}}</button>
              </div>
              <div v-if="categoryEdit?.key===group.key" class="inline-editor">
                <strong>{{t('item_packs.group_destination')}} — {{group.path.at(-1)||t('item_packs.no_category')}}</strong>
                <div class="editor-controls"><input v-model="categorySearch" type="search" :placeholder="t('item_packs.search_category')" /><select v-model="categoryChoice" :aria-label="t('item_packs.destination')"><option value="source">{{t('item_packs.original_category')}}</option><option value="none">{{t('item_packs.no_category')}}</option><option value="custom">{{t('item_packs.new_path')}}</option><option v-for="path in categoryCandidates" :key="JSON.stringify(path)" :value="JSON.stringify(path)">{{path.join(' / ')}}</option></select></div>
                <input v-if="categoryChoice==='custom'" v-model="categoryCustom" :placeholder="t('item_packs.path_prompt')" />
                <div class="pack-controls"><button type="button" :disabled="!validCategoryChoice||busy" class="primary-action" @click="saveCategory">{{t('packs.apply')}}</button><button type="button" @click="closeCategory">{{t('item_packs.close_editor')}}</button></div>
              </div>
              <template v-if="!collapsedGroups.has(group.key)">
                <template v-for="index in group.direct.filter(i=>rows[i]?.selected)" :key="index">
                  <div class="tree-row item-tree-row">
                    <div class="tree-source" :style="{paddingInlineStart:Math.min(group.path.length,12)*16+24+'px'}"><span aria-hidden="true">·</span><span>{{rows[index]!.item.title}}</span></div>
                    <div class="tree-target">{{pathLabel(rows[index]!.destination)}} <small v-if="rows[index]!.destination.length&&!existing.has(JSON.stringify(rows[index]!.destination))" class="state-tag new">{{t('item_packs.mapping_create')}}</small></div>
                    <button class="quiet-action edit-action" type="button" :disabled="busy" @click="openCategory(index)">{{t('item_packs.change')}}</button>
                  </div>
                  <div v-if="categoryEdit?.key==='item:'+index" class="inline-editor">
                    <strong>{{rows[index]!.item.title}}</strong>
                    <div class="editor-controls"><input v-model="categorySearch" type="search" :placeholder="t('item_packs.search_category')" /><select v-model="categoryChoice" :aria-label="t('item_packs.destination')"><option value="source">{{t('item_packs.original_category')}}</option><option value="none">{{t('item_packs.no_category')}}</option><option value="custom">{{t('item_packs.new_path')}}</option><option v-for="path in categoryCandidates" :key="JSON.stringify(path)" :value="JSON.stringify(path)">{{path.join(' / ')}}</option></select></div>
                    <input v-if="categoryChoice==='custom'" v-model="categoryCustom" :placeholder="t('item_packs.path_prompt')" />
                    <div class="pack-controls"><button type="button" :disabled="!validCategoryChoice||busy" class="primary-action" @click="saveCategory">{{t('packs.apply')}}</button><button type="button" @click="closeCategory">{{t('item_packs.close_editor')}}</button></div>
                  </div>
                </template>
              </template>
            </template>
          </div>
          <p v-if="missingDestination" class="pack-error">{{t('item_packs.error_category_missing')}}</p>
        </div>
        <div v-if="catalogRows.length" class="mapping-section">
          <div class="section-heading"><h4>{{t('item_packs.match_catalog')}}</h4><label class="check-line"><input v-model="rememberMatches" :disabled="busy" type="checkbox" @change="confirmed=false" /> {{t('item_packs.remember_matches')}}</label></div>
          <p class="muted">{{t('item_packs.match_catalog_hint')}}</p>
          <div class="mapping-totals">
            <span class="state-tag match">{{t('item_packs.mapping_existing')}}: {{catalogTotals.match}}</span>
            <span class="state-tag new">{{t('item_packs.mapping_create')}}: {{catalogTotals.create}}</span>
            <span v-if="catalogTotals.attention" class="state-tag attention">{{t('item_packs.mapping_attention')}}: {{catalogTotals.attention}}</span>
          </div>
          <div class="filter-row">
            <button type="button" :class="{filterActive:catalogFilter==='attention'}" @click="catalogFilter='attention'">{{t('item_packs.mapping_attention')}} ({{catalogTotals.attention}})</button>
            <button type="button" :class="{filterActive:catalogFilter==='create'}" @click="catalogFilter='create'">{{t('item_packs.mapping_create')}} ({{catalogTotals.create}})</button>
            <button type="button" :class="{filterActive:catalogFilter==='all'}" @click="catalogFilter='all'">{{t('item_packs.mapping_all')}} ({{catalogRows.length}})</button>
            <input v-model="catalogSearch" type="search" :placeholder="t('item_packs.search_mapping')" />
          </div>
          <p v-if="unresolvedCatalog" class="pack-warning">{{t('item_packs.resolve_required')}}</p>
          <p v-if="!visibleCatalog.length" class="empty-note">{{catalogFilter==='attention'&&!catalogSearch?t('item_packs.no_attention'):t('item_packs.no_matches')}}</p>
          <template v-for="kind in (['vendor','property'] as const)" :key="kind">
            <div v-if="visibleCatalog.some(d=>d.kind===kind)" class="catalog-table">
              <h5>{{kind==='vendor'?t('item_packs.vendor'):t('item_packs.properties')}}</h5>
              <div class="catalog-columns"><span>{{t('item_packs.source')}}</span><span>{{t('item_packs.mapping_result')}}</span><span>{{t('item_packs.mapping_status')}}</span><span></span></div>
              <template v-for="def in visibleCatalog.filter(d=>d.kind===kind)" :key="catalogKey(def)">
                <div class="catalog-row">
                  <span>{{def.name}}<small v-if="def.unit" class="muted"> · {{def.unit}}</small></span>
                  <span>{{catalogDestinationLabel(def)}}<small v-if="dictionaryConversion(def)" class="dictionary-conversion">{{t('item_packs.dictionary_conversion')}} · {{destinationDefinition(def)?.dictionary}}</small></span>
                  <span><small class="state-tag" :class="catalogState(def)">{{catalogStateLabel(def)}}</small></span>
                  <button class="quiet-action edit-action" type="button" :disabled="busy" @click="openCatalog(def)">{{t('item_packs.change')}}</button>
                </div>
                <div v-if="catalogEdit===catalogKey(def)" class="inline-editor">
                  <strong>{{def.name}}</strong>
                  <div class="editor-controls"><input v-model="targetSearch" type="search" :placeholder="t('item_packs.search_mapping')" /><select v-model="catalogChoice" :aria-label="t('item_packs.local_record')"><option value="">{{t('item_packs.match_automatic')}} — {{automaticTargetLabel(def)}}</option><option v-for="target in filteredTargets(def)" :key="target.name" :value="target.name">{{target.name}}{{target.unit?' ('+target.unit+')':''}}{{target.dictionary?' — '+target.dictionary:''}}</option></select></div>
                  <div class="pack-controls"><button type="button" class="primary-action" :disabled="busy" @click="saveCatalog(def)">{{t('packs.apply')}}</button><button type="button" @click="catalogEdit=null">{{t('item_packs.close_editor')}}</button></div>
                </div>
              </template>
            </div>
          </template>
        </div>
        <div class="wizard-actions"><button type="button" :disabled="busy" @click="goStep(2)">← {{t('item_packs.back')}}</button><button class="primary-action" type="button" :disabled="busy||missingDestination||unresolvedCatalog||!selectedCount" @click="goStep(4)">{{t('item_packs.next')}} →</button></div>
      </div>
      <div v-else-if="wizardStep===4 && preview" class="wizard-content">
        <h4>{{t('item_packs.step_review')}}</h4>
        <p class="muted">{{t('item_packs.review_hint')}}</p>
        <div class="review-stats">
          <div><strong>{{selectedCount}}</strong><span>{{t('item_packs.review_items')}}</span></div>
          <div><strong>{{selectedCount-mergeCount}}</strong><span>{{t('item_packs.review_created')}}</span></div>
          <div><strong>{{mergeCount}}</strong><span>{{t('item_packs.review_merged')}}</span></div>
          <div><strong>{{destinationCount}}</strong><span>{{t('item_packs.review_categories')}}</span></div>
          <div><strong>{{downloadRemote?remoteAssets.length:0}}</strong><span>{{t('item_packs.review_downloads')}}</span></div>
        </div>
        <div class="review-row"><span>{{t('item_packs.include_data')}}</span><strong>{{importOptionKeys.filter(k=>importOptions[k]).map(optionLabel).join(', ')||'—'}}</strong><button class="quiet-action" type="button" :disabled="busy" @click="goStep(2)">{{t('item_packs.change')}}</button></div>
        <div class="review-row"><span>{{t('item_packs.match_catalog')}}</span><strong>{{t('item_packs.mapping_existing')}}: {{catalogTotals.match}} · {{t('item_packs.mapping_create')}}: {{catalogTotals.create}}</strong><button class="quiet-action" type="button" :disabled="busy" @click="goStep(3)">{{t('item_packs.change')}}</button></div>
        <div v-if="duplicateGroups.length" class="review-row"><span>{{t('item_packs.duplicates_title')}}</span><strong>{{t('item_packs.duplicate_plan',{created:selectedCount-mergeCount,merged:mergeCount})}}</strong><button class="quiet-action" type="button" :disabled="busy" @click="goStep(2)">{{t('item_packs.change')}}</button></div>
        <p v-if="catalogTotals.attention" class="pack-warning">{{t('item_packs.review_attention',{count:catalogTotals.attention})}}</p>
        <p v-if="unresolvedCatalog" class="pack-error">{{t('item_packs.resolve_required')}}</p>
        <p v-if="remoteAssets.length" class="muted">{{!downloadRemote?t('item_packs.remote_disabled'):skipUnavailable?t('item_packs.remote_skip'):t('item_packs.stop_on_failure')}}</p>
        <label class="confirm-line"><input v-model="confirmed" :disabled="busy" type="checkbox" /> {{t('item_packs.confirm')}}</label>
        <div class="wizard-actions"><button type="button" :disabled="busy" @click="goStep(3)">← {{t('item_packs.back')}}</button><button class="primary-action" type="button" :disabled="busy||!confirmed||!selectedCount||missingDestination||unresolvedCatalog" @click="apply">{{t('item_packs.start_import')}} ({{selectedCount}})</button></div>
      </div>
    </section>
    <details v-if="mode==='import'&&pendingAssets.length" class="retry-panel">
      <summary>{{t('item_packs.retry_title')}} ({{pendingAssets.length}})</summary>
      <fieldset :disabled="busy || pendingLoading">
        <p class="muted">{{t('item_packs.retry_explanation')}}</p>
        <div class="pack-controls">
          <button type="button" @click="loadPending">{{t('item_packs.pending_refresh')}}</button>
          <button v-if="pendingAssets.length" type="button" @click="pendingSelected=pendingAssets.map(a=>a.id)">{{t('item_packs.select_all')}}</button>
          <button v-if="pendingAssets.length" type="button" @click="pendingSelected=[]">{{t('item_packs.clear')}}</button>
        </div>
        <p v-if="pendingLoading">{{t('form.loading')}}</p>
        <p v-else-if="!pendingAssets.length">{{t('item_packs.pending_empty')}}</p>
        <div v-for="asset in pendingAssets" :key="asset.id" class="pending-row">
          <label><input v-model="pendingSelected" type="checkbox" :value="asset.id" /> <strong>{{asset.name}}</strong></label>
          <small>{{asset.title}} · {{pendingKind(asset.kind)}} · {{warningLabel(asset.reason)}}</small>
          <div class="pack-controls">
            <NuxtLink v-if="asset.item_id" :to="'/items/'+asset.item_id">{{t('item_packs.pending_open_item')}}</NuxtLink>
            <button type="button" @click="dismissPending(asset.id)">{{t('item_packs.pending_dismiss')}}</button>
          </div>
        </div>
        <button type="button" :disabled="!pendingSelected.length" @click="retryPending">{{t('item_packs.pending_retry')}} ({{pendingSelected.length}})</button>
        <small v-if="pendingAssets.length===128">{{t('item_packs.pending_limit')}}</small>
      </fieldset>
    </details>
    <details v-if="warnings.length" class="pack-warning" open>
      <summary>{{t('item_packs.remote_warnings',{count:warnings.length})}}</summary>
      <div v-for="(w,i) in warnings" :key="i">{{w.name}} — {{warningLabel(w.reason)}}</div>
    </details>
    <NuxtLink to="/items">{{t('items.list')}}</NuxtLink>
  </main>
</template>
<script setup lang="ts">
import type { ItemResponse } from '~/repository/modules/item'
import type { TranslationKey } from '~/i18n/ru'
type Options = { categories:boolean;properties:boolean;vendor:boolean;images:boolean;files:boolean }
type PackAsset = {name:string;description?:string|null;url?:string|null}
type PackItem = {title:string;title_print?:string|null;vendor?:string|null;vendor_logo?:PackAsset|null;category_path:string[];images:PackAsset[];files:PackAsset[];properties:{name:string;values:string[]}[]}
type Progress = {stage:string;current:number;total:number;name?:string|null;phase?:string;host?:string;received_bytes?:number;total_bytes?:number|null;detail_kind?:string;detail_name?:string}
type Warning = {name:string;reason:string}
type PendingAsset = {id:number;item_id:number|null;vendor_id:number|null;kind:string;title:string;name:string;reason:string}
type CatalogDefinition = {kind:'vendor'|'property';name:string;detail?:string|null;unit?:string|null;dictionary?:string|null;group?:string|null}
type DuplicateCandidate = {id:number;title:string;score:number;matches:number;recommended:boolean;conflicts:{name:string;source_name?:string;can_replace?:boolean;existing:string[];incoming:string[];existing_unit?:string;incoming_unit?:string}[]}
type DuplicateGroup = {index:number;candidates:DuplicateCandidate[]}
type Preview = {duplicates?:DuplicateGroup[];items:PackItem[];categories:string[][];catalog:{conflict:number;renamed?:number;entries:{path:string[];action:string;destination?:string}[]};catalog_sources?:CatalogDefinition[];catalog_targets?:CatalogDefinition[];saved_matches?:{kind:string;source:string;target:string}[]}
type Row = {item:PackItem;selected:boolean;destination:string[]}
type Group = {key:string;path:string[];indices:number[];direct:number[]}
const props=defineProps<{mode:'import'|'export'}>()
const {t}=useI18n()
const {$api}=useNuxtApp()
const route=useRoute()
const defaults=():Options=>({categories:true,properties:true,vendor:true,images:true,files:true})
const optionKeys=['categories','properties','vendor','images','files'] as const
const importOptionKeys=['properties','vendor','images','files'] as const
const optionLabel=(k:keyof Options)=>t(('item_packs.'+k) as TranslationKey)
const exportOptions=reactive(defaults()),importOptions=reactive(defaults())
const picked=ref(new Map<number,string>()),page=ref(1),lastPage=ref(1),pageItems=ref<ItemResponse[]>([])
const loading=ref(false),busy=ref(false),error=ref(''),message=ref('')
const file=shallowRef<File|null>(null),preview=shallowRef<Preview|null>(null),rows=ref<Row[]>([])
const duplicateTargets=reactive<Record<number,number>>({})
const conflictChoices=reactive<Record<number,Record<string,string[]>>>({})
const duplicateGroups=computed(()=>(preview.value?.duplicates||[]).filter(g=>rows.value[g.index]?.selected).map(g=>({...g,candidates:g.candidates.filter(c=>c.id>0||rows.value[-c.id-1]?.selected)})).filter(g=>g.candidates.length))
function activeTarget(index:number){const id=duplicateTargets[index];return id&& (id>0||rows.value[-id-1]?.selected)?id:undefined}
const mergeCount=computed(()=>rows.value.filter((r,i)=>r.selected&&activeTarget(i)).length)
function duplicateCandidate(g:DuplicateGroup){return g.candidates.find(c=>c.id===activeTarget(g.index))||g.candidates[0]}
function chooseDuplicate(g:DuplicateGroup,id?:number){if(id)duplicateTargets[g.index]=id;else delete duplicateTargets[g.index];delete conflictChoices[g.index];confirmed.value=false}
function toggleDuplicate(g:DuplicateGroup,on:boolean){chooseDuplicate(g,on?duplicateCandidate(g)?.id:undefined)}
function resolveConflict(index:number,source:string,existing:string[],incoming:boolean){if(!conflictChoices[index])conflictChoices[index]={};if(incoming)conflictChoices[index]![source]=existing.slice();else delete conflictChoices[index]![source];confirmed.value=false}
function archiveCard(n:number){return t('item_packs.archive_card',{n})}
function candidateOrigin(id:number){return id<0?archiveCard(-id):t('item_packs.local_record')}
function targetOrigin(g:DuplicateGroup){return candidateOrigin(duplicateCandidate(g)!.id)}
function duplicateLabel(c:DuplicateCandidate){return candidateOrigin(c.id)+' · '+c.title+' — '+c.score+'%'}
const duplicateSections=computed(()=>{
  const local:DuplicateGroup[]=[], archive:DuplicateGroup[]=[], mixed:DuplicateGroup[]=[]
  for(const g of duplicateGroups.value){
    const inDatabase=g.candidates.some(c=>c.id>0)
    const inArchive=g.candidates.some(c=>c.id<0)
    if(inDatabase && inArchive) mixed.push(g)
    else if(inArchive) archive.push(g)
    else local.push(g)
  }
  return [
    {kind:'local',groups:local,title:t('item_packs.local_matches'),hint:t('item_packs.duplicates_hint'),column:t('item_packs.local_record')},
    {kind:'archive',groups:archive,title:t('item_packs.archive_matches'),hint:t('item_packs.archive_duplicates_hint'),column:t('item_packs.other_card')},
    {kind:'mixed',groups:mixed,title:t('item_packs.mixed_matches'),hint:t('item_packs.mixed_hint'),column:t('item_packs.merge_target')},
  ].filter(section=>section.groups.length)
})
watch(()=>rows.value.map(r=>r.selected),()=>{for(const key of Object.keys(duplicateTargets)){const i=Number(key);if(!rows.value[i]?.selected||!activeTarget(i)){delete duplicateTargets[i];delete conflictChoices[i]}}})
const createCategories=ref(true),confirmed=ref(false),groupDestination=reactive<Record<string,string>>({})
const wizardSteps=['item_packs.step_archive','item_packs.step_contents','item_packs.step_mapping','item_packs.step_review'] as const
const wizardStep=ref(1),wizardReach=ref(1),fileInputKey=ref(0)
const collapsedGroups=ref(new Set<string>())
const categoryEdit=ref<{key:string;group?:Group;index?:number}|null>(null)
const categorySearch=ref(''),categoryChoice=ref('source'),categoryCustom=ref('')
const catalogEdit=ref<string|null>(null),catalogChoice=ref(''),targetSearch=ref('')
const catalogFilter=ref<'attention'|'create'|'all'>('attention'),catalogSearch=ref('')
function goStep(step:number){
  if(busy.value||step<1||step>4||step>1&&!preview.value||step>2&&!selectedCount.value||step===4&&(missingDestination.value||unresolvedCatalog.value))return
  wizardStep.value=step;wizardReach.value=Math.max(wizardReach.value,step);confirmed.value=false
  closeCategory();catalogEdit.value=null
  nextTick(()=>document.querySelector('.wizard-steps')?.scrollIntoView({block:'start'}))
}
function setAll(on:boolean){rows.value.forEach(r=>r.selected=on);confirmed.value=false}
function pathLabel(path:string[]){return path.join(' / ')||t('item_packs.no_category')}
function groupTarget(group:Group):string[]|null{
  const targets=group.indices.filter(i=>rows.value[i]?.selected).map(i=>{
    const row=rows.value[i]!
    const suffix=row.item.category_path.slice(group.path.length)
    const path=row.destination
    if(!path.length)return []
    if(suffix.length&&JSON.stringify(path.slice(-suffix.length))!==JSON.stringify(suffix))return null
    return suffix.length?path.slice(0,-suffix.length):path
  })
  if(!targets.length)return group.path
  return targets[0]!==null&&targets.every(p=>JSON.stringify(p)===JSON.stringify(targets[0]))?targets[0]!:null
}
function toggleGroup(key:string){
  const next=new Set(collapsedGroups.value)
  if(next.has(key))next.delete(key);else next.add(key)
  collapsedGroups.value=next
}
const visibleGroups=computed(()=>groups.value.filter(g=>g.indices.some(i=>rows.value[i]?.selected)&&!g.path.slice(0,-1).some((_,i)=>collapsedGroups.value.has(JSON.stringify(g.path.slice(0,i+1))))))
const categoryCandidates=computed(()=>{
  const q=categorySearch.value.trim().toLowerCase()
  const paths=preview.value?.categories||[]
  return paths.filter(path=>JSON.stringify(path)===categoryChoice.value||path.join(' / ').toLowerCase().includes(q))
})
const validCategoryChoice=computed(()=>categoryChoice.value!=='custom'||categoryCustom.value.split('/').some(s=>s.trim()))
function openCategory(target:Group|number){
  const index=typeof target==='number'?target:undefined
  const group=typeof target==='number'?undefined:target
  const current=index!==undefined?rows.value[index]!.destination:groupTarget(group!)||group!.path
  categoryEdit.value={key:index!==undefined?'item:'+index:group!.key,group,index}
  categorySearch.value='';categoryCustom.value=current.join(' / ')
  categoryChoice.value=!current.length?'none':existing.value.has(JSON.stringify(current))?JSON.stringify(current):'custom'
  catalogEdit.value=null
}
function closeCategory(){categoryEdit.value=null}
function saveCategory(){
  const target=categoryEdit.value
  if(!target||!validCategoryChoice.value)return
  const value=categoryChoice.value==='custom'?JSON.stringify(categoryCustom.value.split('/').map(s=>s.trim()).filter(Boolean)):categoryChoice.value
  if(target.group)mapGroup(target.group,value);else if(target.index!==undefined)mapItem(target.index,value)
  closeCategory()
}
const destinationCount=computed(()=>new Set(rows.value.filter(r=>r.selected&&r.destination.length).map(r=>JSON.stringify(r.destination))).size)
const downloadRemote=ref(true),skipUnavailable=ref(false),warnings=ref<Warning[]>([])
const catalogMatches=reactive<Record<string,string>>({})
const rememberMatches=ref(true)
const pendingAssets=ref<PendingAsset[]>([]),pendingSelected=ref<number[]>([]),pendingLoading=ref(false)
const pendingKind=(kind:string)=>t(({
  image:'item_packs.images',file:'item_packs.files',vendor_logo:'item_packs.vendor_logo'
} as Record<string,TranslationKey>)[kind]||'item_packs.files')
async function loadPending(){
  if(props.mode!=='import'||pendingLoading.value)return
  pendingLoading.value=true
  try{
    const response=await fetch('/api/item-packs/pending',{headers:authHeaders(),cache:'no-store'})
    if(!response.ok)throw responseError(response.status,await response.json().catch(()=>({})))
    const rows:PendingAsset[]=await response.json()
    pendingAssets.value=rows
    pendingSelected.value=rows.map(r=>r.id)
  }catch(e){error.value=err(e)}finally{pendingLoading.value=false}
}
async function dismissPending(id:number){
  if(busy.value||pendingLoading.value||!window.confirm(t('item_packs.pending_dismiss_confirm')))return
  pendingLoading.value=true;error.value=''
  try{
    const response=await fetch('/api/item-packs/pending/'+id,{method:'DELETE',headers:authHeaders(),cache:'no-store'})
    if(!response.ok)throw responseError(response.status,await response.json().catch(()=>({})))
    pendingAssets.value=pendingAssets.value.filter(a=>a.id!==id)
    pendingSelected.value=pendingSelected.value.filter(n=>n!==id)
  }catch(e){error.value=err(e)}finally{pendingLoading.value=false}
}
async function retryPending(){
  if(busy.value||pendingLoading.value||!pendingSelected.value.length)return
  busy.value=true;error.value='';message.value='';warnings.value=[]
  beginOperation('retry')
  let success=false
  const id=jobId();startPolling(id)
  try{
    const headers=authHeaders();headers.set('Content-Type','application/json');headers.set('x-homestore-pack-job',id)
    const response=await fetch('/api/item-packs/retry',{method:'POST',headers,body:JSON.stringify({ids:pendingSelected.value}),cache:'no-store'})
    const result=await response.json().catch(()=>({}))
    if(!response.ok)throw responseError(response.status,result)
    success=true
    message.value=t('item_packs.pending_done',{completed:result.completed,remaining:result.remaining,skipped:result.skipped})
  }catch(e){
    if(e instanceof Error&&e.message===t('item_packs.import_cancelled'))message.value=e.message
    else error.value=err(e)
  }finally{stopPolling();endOperation(success);busy.value=false;await loadPending()}
}
const catalogKey=(row:CatalogDefinition)=>JSON.stringify([row.kind,row.name])
const catalogRows=computed(()=>{
  const selected=new Set<string>()
  for(const row of rows.value){
    if(!row.selected)continue
    if(importOptions.vendor&&row.item.vendor)selected.add(JSON.stringify(['vendor',row.item.vendor]))
    if(importOptions.properties)for(const p of row.item.properties)selected.add(JSON.stringify(['property',p.name]))
  }
  return (preview.value?.catalog_sources||[]).filter(r=>selected.has(catalogKey(r)))
})
const textToDictionary=(row:CatalogDefinition,target:CatalogDefinition)=>row.kind==='property'&&target.kind==='property'&&row.detail==='string'&&!row.unit&&!row.dictionary&&target.detail==='dictionary'&&!target.unit&&!!target.dictionary
const dictionaryRemap=(row:CatalogDefinition,target:CatalogDefinition)=>row.kind==='property'&&target.kind==='property'&&row.name.trim().replace(/\s+/gu,' ').toLowerCase()===target.name.trim().replace(/\s+/gu,' ').toLowerCase()&&row.detail==='dictionary'&&target.detail==='dictionary'&&!row.unit&&!target.unit&&!!row.dictionary&&!!target.dictionary&&row.dictionary!==target.dictionary
const compatibleTargets=(row:CatalogDefinition)=>(preview.value?.catalog_targets||[]).filter(r=>r.kind===row.kind&&(row.kind==='vendor'||((r.detail??null)===(row.detail??null)&&(r.unit??null)===(row.unit??null)&&(r.dictionary??null)===(row.dictionary??null))||textToDictionary(row,r)||dictionaryRemap(row,r)))
function catalogEntry(row:CatalogDefinition){return preview.value?.catalog.entries.find(e=>JSON.stringify(e.path)===catalogKey(row))}
function automaticTarget(row:CatalogDefinition){return catalogEntry(row)?.destination||row.name}
function catalogDestination(row:CatalogDefinition){return catalogMatches[catalogKey(row)]||automaticTarget(row)}
function destinationDefinition(row:CatalogDefinition){return compatibleTargets(row).find(r=>r.name===catalogDestination(row))}
function automaticTargetLabel(row:CatalogDefinition){
  const entry=catalogEntry(row)
  if(!entry||entry.action==='conflict')return t('item_packs.mapping_unresolved')
  const target=automaticTarget(row)
  return t(compatibleTargets(row).some(r=>r.name===target)?'item_packs.mapping_use_named':'item_packs.mapping_create_named',{name:target})
}
function catalogDestinationLabel(row:CatalogDefinition){
  const target=catalogMatches[catalogKey(row)]
  return target?t('item_packs.mapping_use_named',{name:target}):automaticTargetLabel(row)
}
function dictionaryConversion(row:CatalogDefinition){const target=destinationDefinition(row);return !!target&&(textToDictionary(row,target)||dictionaryRemap(row,target))}
function catalogState(row:CatalogDefinition):'match'|'create'|'attention'{
  if(catalogMatches[catalogKey(row)])return 'match'
  if(dictionaryConversion(row))return 'attention'
  const action=catalogEntry(row)?.action
  if(action==='rename'||action==='conflict'||action===undefined)return 'attention'
  return action==='create'?'create':'match'
}
function catalogStateLabel(row:CatalogDefinition){
  return t(catalogState(row)==='match'?'item_packs.mapping_existing':catalogState(row)==='create'?'item_packs.mapping_create':'item_packs.mapping_attention')
}
const unresolvedCatalog=computed(()=>catalogRows.value.some(r=>!catalogMatches[catalogKey(r)]&&(catalogEntry(r)?.action==='conflict'||!catalogEntry(r))))
const catalogTotals=computed(()=>{
  const counts={match:0,create:0,attention:0}
  for(const row of catalogRows.value)counts[catalogState(row)]++
  return counts
})
const visibleCatalog=computed(()=>{
  const q=catalogSearch.value.trim().toLowerCase()
  return catalogRows.value.filter(r=>(catalogFilter.value==='all'||catalogState(r)===catalogFilter.value)&&[r.name,catalogDestination(r),r.unit||''].join(' ').toLowerCase().includes(q))
})
function openCatalog(row:CatalogDefinition){
  catalogEdit.value=catalogKey(row);catalogChoice.value=catalogMatches[catalogKey(row)]||'';targetSearch.value='';closeCategory()
}
function filteredTargets(row:CatalogDefinition){
  const q=targetSearch.value.trim().toLowerCase()
  return compatibleTargets(row).filter(r=>r.name===catalogChoice.value||r.name.toLowerCase().includes(q))
}
function saveCatalog(row:CatalogDefinition){
  const key=catalogKey(row)
  if(catalogChoice.value)catalogMatches[key]=catalogChoice.value;else delete catalogMatches[key]
  catalogEdit.value=null;confirmed.value=false
}
function canonicalPath(path:string[],categories:string[][]){
  const normalized=(s:string)=>s.trim().replace(/\s+/gu,' ').toLowerCase()
  let out:string[]=[]
  for(const part of path){
    const p=[...out,part]
    const exact=categories.find(c=>JSON.stringify(c)===JSON.stringify(p))
    if(exact){out=[...exact];continue}
    const matches=categories.filter(c=>c.length===p.length&&JSON.stringify(c.slice(0,-1))===JSON.stringify(out)&&normalized(c[c.length-1]!)===normalized(part))
    out=matches.length===1?[...matches[0]!]:p
  }
  return out
}
const progress=ref<Progress|null>(null)
const operation=ref<'preview'|'import'|'retry'|'export'>('preview')
const stageGroups=computed(()=>operation.value==='retry'?['downloading','validating','saving','committing']:['uploading','reading','downloading','validating','catalog','saving','committing'])
const completedStages=ref(0),elapsed=ref(0),pollProblem=ref(false)
let startedAt=0
let elapsedTimer:ReturnType<typeof setInterval>|null=null
function beginOperation(kind:typeof operation.value){
  operation.value=kind;completedStages.value=0;elapsed.value=0;pollProblem.value=false
  startedAt=Date.now();if(elapsedTimer!==null)clearInterval(elapsedTimer)
  elapsedTimer=setInterval(()=>{elapsed.value=Math.floor((Date.now()-startedAt)/1000)},500)
  progress.value={stage:kind==='export'?'exporting':kind==='retry'?'reading':'uploading',current:0,total:0}
  nextTick(()=>document.querySelector('.item-packs-page .progress-box')?.scrollIntoView({block:'start'}))
}
function endOperation(success:boolean){
  if(elapsedTimer!==null){clearInterval(elapsedTimer);elapsedTimer=null}
  if(success){completedStages.value=stageGroups.value.length;progress.value={stage:'done',current:1,total:1}}
  else progress.value=null
}
function formatBytes(n:number){return n>=1048576?(n/1048576).toFixed(2)+' MiB':(n/1024).toFixed(1)+' KiB'}
function stageText(stage:string){return t(({
  uploading:'item_packs.stage_uploading',reading:'item_packs.stage_reading',waiting:'item_packs.stage_waiting',
  downloading:'item_packs.stage_downloading',validating:'item_packs.stage_validating',
  categories:'item_packs.stage_categories',catalog:'item_packs.stage_catalog',saving:'item_packs.stage_saving',
  committing:'item_packs.stage_committing',cancelling:'item_packs.stage_cancelling',exporting:'item_packs.stage_exporting',done:'item_packs.stage_done'
} as Record<string,TranslationKey>)[stage]||'form.loading')}
function updateProgress(value:Progress){
  if(progress.value?.stage==='cancelling')return
  progress.value=value
  const group=value.stage==='categories'?'catalog':value.stage==='waiting'?'reading':value.stage
  const index=stageGroups.value.indexOf(group)
  if(index>=0)completedStages.value=Math.max(completedStages.value,index)
}
const phaseText=computed(()=>t(({resolving:'item_packs.phase_resolving',connecting:'item_packs.phase_connecting',receiving:'item_packs.phase_receiving'} as Record<string,TranslationKey>)[progress.value?.phase||'']||'item_packs.stage_downloading'))
const detailText=computed(()=>t(({image:'item_packs.save_image',file:'item_packs.save_file',logo:'item_packs.save_logo'} as Record<string,TranslationKey>)[progress.value?.detail_kind||'']||'item_packs.stage_saving'))
let pollTimer:ReturnType<typeof setTimeout>|null=null
let currentJob=''
const serverReady=ref(false),cancelPending=ref(false)
const canCancel=computed(()=>busy.value&&serverReady.value&&!cancelPending.value&&progress.value?.stage!=='uploading'&&progress.value?.stage!=='committing'&&progress.value?.stage!=='cancelling')
async function cancelImport(){
  if(!canCancel.value||!currentJob)return
  const id=currentJob
  cancelPending.value=true
  try{
    const response=await fetch('/api/item-packs/cancel/'+id,{method:'POST',headers:authHeaders(),cache:'no-store'})
    if(currentJob!==id)return
    if(!response.ok){cancelPending.value=false;return}
    const result=await response.json()
    if(currentJob!==id)return
    if(result.accepted){progress.value={stage:'cancelling',current:0,total:0}}
    else{progress.value={stage:'committing',current:0,total:0};cancelPending.value=false}
  }catch{if(currentJob===id){cancelPending.value=false;error.value=t('item_packs.network_error')}}
}
const remoteAssets=computed(()=>{
  const map=new Map<string,Set<string>>()
  for(const row of rows.value){
    if(!row.selected)continue
    const assets:PackAsset[]=[]
    if(importOptions.images){assets.push(...row.item.images);if(importOptions.vendor&&row.item.vendor_logo)assets.push(row.item.vendor_logo)}
    if(importOptions.files)assets.push(...row.item.files)
    for(const a of assets){if(a.url){const names=map.get(a.url)||new Set<string>();names.add(a.name);map.set(a.url,names)}}
  }
  return [...map].map(([url,names])=>({url,names:[...names]}))
})
const stageLabel=computed(()=>stageText(progress.value?.stage||'waiting'))
const warningLabel=(reason:string)=>t(({
  disabled:'item_packs.remote_disabled',unsafe:'item_packs.remote_unsafe',too_large:'item_packs.error_too_large',
  checksum:'item_packs.remote_checksum',invalid_image:'item_packs.remote_invalid',invalid_file:'item_packs.remote_invalid',download:'item_packs.remote_failed'
} as Record<string,TranslationKey>)[reason]||'item_packs.remote_failed')
function authHeaders(){
  const headers=new Headers()
  const token=localStorage.getItem('home-store-token')
  if(token)headers.set('Authorization','Bearer '+token)
  return headers
}
function stopPolling(){currentJob='';serverReady.value=false;cancelPending.value=false;if(pollTimer!==null){clearTimeout(pollTimer);pollTimer=null}}
function startPolling(id:string){
  stopPolling();currentJob=id
  const poll=async()=>{
    if(currentJob!==id)return
    try{
      const response=await fetch('/api/item-packs/progress/'+id,{headers:authHeaders(),cache:'no-store'})
      if(response.ok){
        const value:Progress|null=await response.json()
        if(currentJob===id&&value&&typeof value.stage==='string'){
          serverReady.value=true;pollProblem.value=false
          if(progress.value?.stage!=='uploading')updateProgress(value)
        }else if(currentJob===id&&progress.value?.stage!=='uploading'&&!serverReady.value){pollProblem.value=true}
      }else if(currentJob===id)pollProblem.value=true
    }catch{if(currentJob===id)pollProblem.value=true}
    if(currentJob===id)pollTimer=setTimeout(poll,700)
  }
  void poll()
}
onBeforeUnmount(()=>{stopPolling();if(elapsedTimer!==null)clearInterval(elapsedTimer)})
function jobId(){return Array.from(crypto.getRandomValues(new Uint8Array(24)),b=>b.toString(16).padStart(2,'0')).join('')}
const selectedCount=computed(()=>rows.value.filter(r=>r.selected).length)
const existing=computed(()=>new Set((preview.value?.categories||[]).map(p=>JSON.stringify(p))))
const missingDestination=computed(()=>!createCategories.value&&rows.value.some(r=>r.selected&&r.destination.length&&!existing.value.has(JSON.stringify(r.destination))))
const groups=computed(()=>{
  const map=new Map<string,Group>()
  rows.value.forEach((r,index)=>{
    const source=r.item.category_path
    const paths=source.length?source.map((_,i)=>source.slice(0,i+1)):[[]]
    paths.forEach((path,i)=>{
      const key=JSON.stringify(path)
      const group=map.get(key)||{key,path,indices:[],direct:[]}
      group.indices.push(index)
      if(i===paths.length-1)group.direct.push(index)
      map.set(key,group)
    })
  })
  return [...map.values()].sort((a,b)=>{
    for(let i=0;i<Math.min(a.path.length,b.path.length);i++){
      const av=a.path[i]!,bv=b.path[i]!
      if(av!==bv){const n=av.localeCompare(bv);return n || (av<bv?-1:1)}
    }
    return a.path.length-b.path.length
  })
})
const errors:Record<string,TranslationKey>={"Select 1–1000 distinct items":"item_packs.error_selection_invalid","Pack must contain 1–1000 items":"item_packs.error_selection_invalid","Select items to import":"item_packs.error_selection_invalid","Invalid or duplicate item selection":"item_packs.error_selection_invalid","Invalid destination category":"item_packs.error_category_invalid","Destination category does not exist":"item_packs.error_category_missing","Invalid ZIP":"item_packs.error_zip_invalid","Invalid item pack manifest":"item_packs.error_zip_invalid","Unsupported item pack":"item_packs.error_zip_invalid","Invalid item JSON":"item_packs.error_zip_invalid","Invalid item JSON path":"item_packs.error_zip_invalid","Unexpected ZIP entries":"item_packs.error_zip_invalid","Invalid or duplicate ZIP entry":"item_packs.error_zip_invalid","ZIP exceeds 64 MiB":"item_packs.error_too_large","Uncompressed ZIP exceeds 64 MiB":"item_packs.error_too_large","Pack exceeds 64 MiB":"item_packs.error_too_large","ZIP entry too large":"item_packs.error_too_large","JSON entry too large":"item_packs.error_too_large","Asset checksum or size mismatch":"item_packs.error_asset_invalid","Invalid media references":"item_packs.error_asset_invalid","File storage unavailable":"item_packs.error_storage_unavailable","Missing catalog definition":"item_packs.error_catalog_invalid","Missing property definition":"item_packs.error_catalog_invalid","Invalid catalog fields":"item_packs.error_catalog_invalid","Invalid catalog name or kind":"item_packs.error_catalog_invalid","Missing catalog dependency":"item_packs.error_catalog_invalid","Duplicate catalog key":"item_packs.error_catalog_invalid","Invalid property values":"item_packs.error_property_invalid","Invalid dictionary conversion value":"item_packs.error_property_invalid","Ambiguous dictionary conversion value":"item_packs.match_ambiguous","Invalid typed value":"item_packs.error_property_invalid","Invalid property value":"item_packs.error_property_invalid","Invalid item fields":"item_packs.error_item_invalid","Invalid item properties":"item_packs.error_property_invalid","Cannot assign imported property":"item_packs.error_catalog_invalid","Invalid remote URL":"item_packs.remote_unsafe","Unsafe remote URL":"item_packs.remote_unsafe","Remote download failed":"item_packs.remote_failed","Remote download timeout":"item_packs.remote_failed","Remote file too large":"item_packs.error_too_large","Remote checksum mismatch":"item_packs.remote_checksum","Invalid remote file":"item_packs.remote_invalid","Too many remote files":"item_packs.remote_limit","Another import is running":"item_packs.import_busy","Invalid catalog file":"item_packs.error_catalog_invalid","Ambiguous catalog match":"item_packs.match_ambiguous","Invalid retry selection":"item_packs.pending_invalid","Invalid queued asset":"item_packs.remote_invalid","Import cancelled":"item_packs.import_cancelled","Invalid catalog match":"item_packs.match_invalid","Catalog match target not found":"item_packs.match_invalid","Incompatible catalog match":"item_packs.match_incompatible","Catalog definitions conflict; deselect the conflicting data or resolve the catalog":"item_packs.error_catalog_invalid"} as Record<string,TranslationKey>
function errorKey(message:unknown){return typeof message==='string'?errors[message]:undefined}
function err(e:unknown){
  if(e instanceof Error && !('data' in e) && e.message.startsWith('HTTP '))return t('item_packs.request_failed',{status:e.message.slice(5)})
  if(e instanceof TypeError)return t('item_packs.network_error')
  if(e instanceof Error && !('data' in e))return e.message
  return t('item_packs.network_error')
}
async function loadPage(n:number){
  loading.value=true
  try{
    const r=await $api.item.list(n,null,null,null,50)
    pageItems.value=r.data.filter(i=>i.is_owner!==false)
    page.value=r.meta.current_page;lastPage.value=Math.max(1,r.meta.last_page)
  }catch(e){error.value=err(e)}finally{loading.value=false}
}
function selectPage(on:boolean){
  for(const item of pageItems.value){if(on)picked.value.set(item.payload.id,item.payload.title);else picked.value.delete(item.payload.id)}
}
function unpick(id:number){picked.value.delete(id)}
function toggle(id:number,title:string,e:Event){if((e.target as HTMLInputElement).checked)picked.value.set(id,title);else unpick(id)}
onMounted(async()=>{
  if(props.mode==='import'){await loadPending();return}
  await loadPage(1)
  const ids=String(route.query.ids||'').split(',').map(Number).filter(n=>Number.isSafeInteger(n)&&n>0)
  for(const id of [...new Set(ids)].slice(0,1000)){
    try{const item=await $api.item.get(id);if(item.is_owner!==false)picked.value.set(id,item.payload.title)}catch(e){error.value=err(e)}
  }
})
function responseError(status:number,v:any):Error{
  const raw=v?.errors?.pack_remote?.[0]
  if(typeof raw==='string'){
    try{
      const asset=JSON.parse(raw)
      if(typeof asset.name==='string'&&typeof asset.url==='string'&&typeof asset.detail==='string'){
        const details:Record<string,TranslationKey>={dns:'item_packs.remote_dns',connect:'item_packs.remote_connect',timeout:'item_packs.remote_timeout',transfer:'item_packs.remote_transfer',html:'item_packs.remote_html',empty:'item_packs.remote_empty',redirect:'item_packs.remote_redirect',unsafe:'item_packs.remote_unsafe',too_large:'item_packs.error_too_large',checksum:'item_packs.remote_checksum',invalid_image:'item_packs.remote_invalid',invalid_file:'item_packs.remote_invalid'}
        const http=/^http:(\d{3})$/.exec(asset.detail)
        const key=details[asset.detail]
        const reason=http?t('item_packs.remote_http',{status:http[1]!}):key?t(key):t('item_packs.remote_failed')
        return new Error([t('item_packs.remote_failed'),asset.name,asset.url,reason].join('\n'))
      }
    }catch{/* Fall back to the standard error for malformed responses. */}
  }
  const key=errorKey(v?.message)
  console.error('Item exchange:',status,v)
  return new Error(key?t(key):t('item_packs.request_failed',{status}))
}
function uploadRequest(path:'preview'|'import',body:File|FormData,id?:string):Promise<any>{
  return new Promise((resolve,reject)=>{
    const xhr=new XMLHttpRequest()
    xhr.open('POST','/api/item-packs/'+path)
    authHeaders().forEach((value,key)=>xhr.setRequestHeader(key,value))
    if(path==='preview')xhr.setRequestHeader('Content-Type','application/zip')
    if(id)xhr.setRequestHeader('x-homestore-pack-job',id)
    xhr.responseType='json'
    progress.value={stage:'uploading',current:0,total:0}
    xhr.upload.onprogress=e=>{if(e.lengthComputable&&progress.value?.stage==='uploading')updateProgress({stage:e.loaded>=e.total?'waiting':'uploading',current:e.loaded>=e.total?0:e.loaded,total:e.loaded>=e.total?0:e.total})}
    xhr.upload.onload=()=>{if(progress.value?.stage==='uploading'||progress.value?.stage==='waiting')updateProgress({stage:'waiting',current:0,total:0})}
    xhr.onload=()=>xhr.status>=200&&xhr.status<300?resolve(xhr.response):reject(responseError(xhr.status,xhr.response))
    xhr.onerror=()=>reject(new Error(t('item_packs.network_error')))
    xhr.onabort=()=>reject(new Error(t('item_packs.network_error')))
    xhr.send(body)
  })
}
async function request(path:string,body:BodyInit,type?:string){
  const headers=new Headers()
  const token=localStorage.getItem('home-store-token')
  if(token)headers.set('Authorization','Bearer '+token)
  if(type)headers.set('Content-Type',type)
  const response=await fetch('/api/item-packs/'+path,{method:'POST',headers,body,cache:'no-store'})
  if(!response.ok){
    const v=await response.json().catch(()=>({}))
    const key=errorKey(v.message)
    const detail=key?t(key):t('item_packs.request_failed',{status:response.status})
    // Keep diagnostics out of localized user-facing errors.
    console.error('Item exchange:',response.status,v)
    throw new Error(detail)
  }
  return response
}
async function exportPack(){
  if(!picked.value.size||busy.value)return
  busy.value=true;error.value='';message.value='';beginOperation('export')
  let success=false
  try{
    const r=await request('export',JSON.stringify({ids:[...picked.value.keys()],options:exportOptions}),'application/json')
    const url=URL.createObjectURL(await r.blob()),a=document.createElement('a')
    a.href=url;a.download='homestore-items.zip';a.click();window.setTimeout(()=>URL.revokeObjectURL(url),30000);success=true
  }catch(e){error.value=err(e)}finally{endOperation(success);busy.value=false}
}
function choose(e:Event){file.value=(e.target as HTMLInputElement).files?.[0]||null;preview.value=null;rows.value=[];wizardStep.value=1;wizardReach.value=1;confirmed.value=false;error.value='';message.value='';warnings.value=[];progress.value=null}
async function inspect(){
  if(!file.value||busy.value)return
  busy.value=true;error.value='';message.value='';preview.value=null;rows.value=[];confirmed.value=false
  beginOperation('preview')
  try{
    const result:Preview=await uploadRequest('preview',file.value)
    preview.value=result;rows.value=result.items.map(item=>({item,selected:true,destination:canonicalPath(item.category_path,result.categories)}))
    for(const k of Object.keys(duplicateTargets))delete duplicateTargets[Number(k)]
    for(const k of Object.keys(conflictChoices))delete conflictChoices[Number(k)]
    // Resolve earlier archive links to their actual roots. Never auto-merge
    // when several distinct roots are plausible or a sibling of the same
    // root has conflicting data.
    function root(target:number):number{
      while(target<0){const next=duplicateTargets[-target-1];if(!next)break;target=next}
      return target
    }
    for(const g of result.duplicates||[]){
      const recommended=g.candidates.filter(c=>c.recommended)
      const roots=new Set(recommended.map(c=>root(c.id)))
      if(roots.size!==1)continue
      const targetRoot=recommended[0]&&root(recommended[0].id)
      if(g.candidates.some(c=>root(c.id)===targetRoot&&c.conflicts.length))continue
      // Local target takes precedence over an archive alias of that target.
      const candidate=recommended.find(c=>c.id>0)||recommended.slice().sort((a,b)=>b.id-a.id)[0]
      if(candidate)duplicateTargets[g.index]=candidate.id
    }
    for(const k of Object.keys(catalogMatches))delete catalogMatches[k]
    for(const m of result.saved_matches||[])catalogMatches[JSON.stringify([m.kind,m.source])]=m.target
    rememberMatches.value=true
    for(const k of Object.keys(groupDestination))delete groupDestination[k]
    Object.assign(importOptions,defaults());downloadRemote.value=true;skipUnavailable.value=false;warnings.value=[]
    wizardStep.value=2;wizardReach.value=2;collapsedGroups.value=new Set();catalogFilter.value='attention';catalogSearch.value='';closeCategory();catalogEdit.value=null
    nextTick(()=>document.querySelector('.wizard-steps')?.scrollIntoView({block:'start'}))
  }catch(e){error.value=err(e)}finally{endOperation(false);busy.value=false}
}
function setGroupSelected(indices:number[],selected:boolean){for(const i of indices)if(rows.value[i])rows.value[i]!.selected=selected;confirmed.value=false}
function pickPath(value:string,current:string[]):string[]|null{
  if(value==='none')return []
  if(value==='custom'){
    const text=window.prompt(t('item_packs.path_prompt'),current.join(' / '))
    if(text===null)return null
    return text.split('/').map(s=>s.trim()).filter(Boolean)
  }
  if(value.startsWith('['))return JSON.parse(value)
  return null
}
function mapGroup(g:Group,value:string){
  if(!value)return
  if(value==='source'){for(const i of g.indices)rows.value[i]!.destination=canonicalPath(rows.value[i]!.item.category_path,preview.value?.categories||[])}
  else{
    const p=pickPath(value,g.path)
    if(p===null){groupDestination[g.key]='';return}
    // Mapping a parent maps its entire subtree, retaining relative descendants.
    // Mapping to no category flattens the group to uncategorized.
    for(const i of g.indices){const r=rows.value[i]!;r.destination=p.length?canonicalPath([...p,...r.item.category_path.slice(g.path.length)],preview.value?.categories||[]):[]}
  }
  groupDestination[g.key]='';confirmed.value=false
}
function destinationValue(row:Row){return JSON.stringify(row.destination)}
function mapItem(index:number,value:string){
  const r=rows.value[index]!
  if(value==='source')r.destination=canonicalPath(r.item.category_path,preview.value?.categories||[])
  else{const p=pickPath(value,r.destination);if(p!==null)r.destination=canonicalPath(p,preview.value?.categories||[])}
  confirmed.value=false
}
async function apply(){
  if(!file.value||!preview.value||!confirmed.value||!selectedCount.value||missingDestination.value||unresolvedCatalog.value||busy.value)return
  busy.value=true;error.value='';message.value=''
  const body=new FormData()
  body.append('archive',file.value)
  body.append('selection',JSON.stringify({options:importOptions,create_categories:createCategories.value,download_remote:downloadRemote.value,skip_unavailable:skipUnavailable.value,remember_matches:rememberMatches.value,duplicates:Object.fromEntries(rows.value.flatMap((r,i)=>r.selected&&activeTarget(i)?[[i,activeTarget(i)]]:[])),conflict_values:importOptions.properties?Object.fromEntries(rows.value.flatMap((r,i)=>r.selected&&activeTarget(i)&&Object.keys(conflictChoices[i]||{}).length?[[i,conflictChoices[i]]]:[])):{},catalog_matches:catalogRows.value.flatMap(def=>catalogMatches[catalogKey(def)]?[{kind:def.kind,source:def.name,target:catalogMatches[catalogKey(def)]}]:[]),selected:rows.value.flatMap((r,index)=>r.selected?[{index,category_path:r.destination}]:[])}))
  warnings.value=[]
  beginOperation('import')
  let success=false
  const id=jobId()
  startPolling(id)
  try{
    const result=await uploadRequest('import',body,id)
    success=true
    message.value=t('item_packs.duplicate_summary',{created:result.created,merged:result.merged||0})
    warnings.value=result.warnings||[]
    preview.value=null;rows.value=[];confirmed.value=false;file.value=null;wizardStep.value=1;wizardReach.value=1;fileInputKey.value++
  }catch(e){
    if(e instanceof Error&&e.message===t('item_packs.import_cancelled')){message.value=e.message;error.value='';confirmed.value=false}
    else error.value=err(e)
  }finally{stopPolling();endOperation(success);busy.value=false;if(success)await loadPending();else if(error.value)nextTick(()=>document.querySelector('.item-packs-page .pack-error[role="alert"]')?.scrollIntoView({block:'start'}))}
}
</script>
<style scoped>
.item-packs-page{max-width:1100px;display:grid;gap:12px}
section,fieldset{border:1px solid color-mix(in srgb,currentColor 22%,transparent);border-radius:8px;padding:12px;min-width:0}
fieldset{display:grid;gap:12px;margin:8px 0}
h3,h4,p{margin:0 0 8px}
.pack-controls,.pack-options,.group-heading{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.pack-options label,.export-items label{display:flex;align-items:center;gap:6px}
.export-items{max-height:300px;overflow:auto;display:grid;gap:6px;padding:4px}
button,select{font:inherit;color:inherit;background:var(--bg-secondary,transparent);border:1px solid color-mix(in srgb,currentColor 40%,transparent);border-radius:5px;padding:6px 10px;max-width:100%}
button:disabled{opacity:.5}
button:not(:disabled){cursor:pointer}
button:not(:disabled):hover,button:focus-visible{background:var(--bg-hover);color:var(--text);border-color:var(--accent)}
.category-tree{display:grid;gap:10px}
.category-group{border-left:2px solid color-mix(in srgb,currentColor 35%,transparent);padding:8px 0 8px 12px;min-width:0}
.mapping-label{display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin:8px 0}
.import-row{display:grid;gap:4px;padding:8px 0 8px 16px;border-top:1px solid color-mix(in srgb,currentColor 16%,transparent)}
.pack-error{color:#d33;white-space:pre-wrap;overflow-wrap:anywhere;scroll-margin-top:16px}
.pack-warning{color:var(--text-secondary,inherit);font-weight:500}
small{opacity:.8}
.pending-row{display:grid;gap:6px;border-top:1px solid color-mix(in srgb,currentColor 16%,transparent);padding:10px 0;overflow-wrap:anywhere}
.progress-box{display:grid;min-width:0;scroll-margin-top:16px;gap:8px;padding:12px;border:1px solid var(--border-strong);border-radius:8px;background:var(--bg-secondary,var(--bg));box-shadow:0 3px 12px #0002}
.stage-list{display:flex;flex-wrap:wrap;gap:6px 16px;font-size:.88rem}
.stage-list>div{opacity:.65}.stage-list .active{opacity:1;font-weight:700}.stage-list .finished{opacity:1;color:var(--accent)}
.progress-box progress{width:100%;height:14px;accent-color:var(--accent)}
.remote-source{overflow-wrap:anywhere;white-space:normal}
.remote-sources{min-width:0}
.remote-source-list{margin-top:10px;border:1px solid color-mix(in srgb,currentColor 18%,transparent);border-radius:6px;overflow:hidden}
.remote-source-columns,.remote-source-row{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,2fr);gap:10px 18px;padding:10px 12px;align-items:start;overflow-wrap:anywhere}
.remote-source-columns{font-size:.86em;background:color-mix(in srgb,currentColor 5%,transparent);color:var(--text-secondary,currentColor)}
.remote-source-row+.remote-source-row{border-top:1px solid color-mix(in srgb,currentColor 15%,transparent)}
.remote-source-names{display:grid;gap:4px;min-width:0}
.remote-source-address{font-size:.9em;color:var(--text-secondary,currentColor);min-width:0}
.dictionary-conversion{display:block;color:var(--accent);margin-top:4px;overflow-wrap:anywhere}

.import-wizard{border:0;padding:0;display:grid;gap:14px}
.wizard-steps{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:4px;padding:0 0 12px;border-bottom:1px solid color-mix(in srgb,currentColor 18%,transparent)}
.wizard-steps button{display:flex;align-items:center;text-align:start;gap:8px;min-width:0;border-color:transparent;background:transparent;padding:10px 8px;line-height:1.2}
.wizard-steps button.current{border-color:var(--accent);background:color-mix(in srgb,var(--accent) 10%,transparent)}
.step-number{display:grid;place-items:center;flex:none;width:26px;height:26px;border:1px solid currentColor;border-radius:50%;font-weight:600}
.wizard-steps .current .step-number,.wizard-steps .passed .step-number{color:var(--accent)}
.wizard-content{display:grid;gap:16px;min-width:0;padding:4px 0}
.wizard-content h4,.mapping-section h4{margin:0;font-size:1.12em}.muted{color:var(--text-secondary,currentColor);opacity:.8}.wizard-content p{margin:0}
.upload-zone{display:grid;justify-items:center;gap:8px;padding:30px 16px;border:1px dashed color-mix(in srgb,currentColor 38%,transparent);border-radius:8px;text-align:center;overflow-wrap:anywhere;cursor:pointer}
.upload-symbol{font-size:2em;color:var(--accent)}
.upload-zone input{max-width:100%;margin-top:8px}
.wizard-actions{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:16px 0;border-top:1px solid color-mix(in srgb,currentColor 18%,transparent)}
button.primary-action{background:color-mix(in srgb,var(--accent) 18%,transparent);color:var(--text,currentColor);border-color:var(--accent);font-weight:600;padding:9px 18px}
button.primary-action:not(:disabled):hover{background:color-mix(in srgb,var(--accent) 30%,transparent);color:var(--text,currentColor)}
.section-heading{display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap}
.product-list{display:grid;border-top:1px solid color-mix(in srgb,currentColor 18%,transparent);max-height:420px;overflow:auto}
.product-row{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:6px 12px;padding:12px 4px;border-bottom:1px solid color-mix(in srgb,currentColor 15%,transparent)}
.product-title,.check-line,.confirm-line{display:flex;align-items:center;gap:8px}
.product-title span{display:grid;gap:4px;overflow-wrap:anywhere}
.product-details{grid-column:1/-1;padding-inline-start:28px}.product-details summary,summary{cursor:pointer}
.property-line{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:10px;padding:4px 0}
.option-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:8px}
.option-grid label{display:flex;align-items:center;gap:8px;padding:12px;border:1px solid color-mix(in srgb,currentColor 18%,transparent);border-radius:6px}
.subpanel,.mapping-section{display:grid;gap:12px;padding:16px 0;border-top:1px solid color-mix(in srgb,currentColor 18%,transparent)}
.mapping-section:first-of-type{border-top:0}
.tree-columns,.tree-row{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr) auto;gap:12px;align-items:center;padding:9px 8px}
.tree-columns,.catalog-columns{font-size:.86em;opacity:.72;border-bottom:1px solid color-mix(in srgb,currentColor 25%,transparent)}
.category-tree{gap:0;border:1px solid color-mix(in srgb,currentColor 18%,transparent);border-radius:6px;overflow:hidden}
.tree-row,.catalog-row{border-bottom:1px solid color-mix(in srgb,currentColor 12%,transparent)}
.tree-source{display:flex;align-items:center;gap:6px;min-width:0;overflow-wrap:anywhere}
.tree-target{overflow-wrap:anywhere;min-width:0}.group-row{background:color-mix(in srgb,currentColor 4%,transparent)}
button.tree-toggle{padding:0 4px;border:0;background:transparent;font-size:1em;flex:none}.folder-symbol{color:var(--accent);flex:none}.count{opacity:.7;white-space:nowrap}
.item-tree-row{font-size:.94em}
button.quiet-action{border-color:transparent;background:transparent;color:var(--accent-ink);padding:4px 8px}
button.quiet-action:not(:disabled):hover{border-color:var(--accent);background:color-mix(in srgb,var(--accent) 10%,transparent);color:var(--text,currentColor)}
.edit-action{white-space:nowrap}
.inline-editor{display:grid;gap:10px;padding:14px;background:color-mix(in srgb,var(--accent) 6%,transparent);border-inline-start:3px solid var(--accent)}
.editor-controls{display:grid;grid-template-columns:minmax(120px,1fr) minmax(0,2fr);gap:8px}
.editor-controls select,.editor-controls input,.inline-editor>input,.filter-row input{min-width:0;width:100%;box-sizing:border-box;font:inherit;color:inherit;background:var(--bg-secondary,var(--bg,transparent));border:1px solid color-mix(in srgb,currentColor 32%,transparent);border-radius:5px;padding:8px}
.mapping-totals,.filter-row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.filter-row input{flex:1;min-width:160px;width:auto}
.filter-row .filterActive{border-color:var(--accent);background:color-mix(in srgb,var(--accent) 12%,transparent)}
.state-tag{display:inline-block;font-size:.85em;border:1px solid color-mix(in srgb,currentColor 25%,transparent);border-radius:4px;padding:3px 7px;line-height:1.3}
.state-tag.match{color:var(--accent)}.state-tag.new{color:inherit}.state-tag.attention{color:#d39a45}
.catalog-table{border:1px solid color-mix(in srgb,currentColor 18%,transparent);border-radius:6px;overflow:hidden}
.catalog-table h5{margin:0;padding:10px 12px;background:color-mix(in srgb,currentColor 5%,transparent);font-size:1em}
.catalog-columns,.catalog-row{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr) minmax(100px,.55fr) auto;gap:10px;align-items:center;padding:10px 12px;overflow-wrap:anywhere}
.empty-note{padding:16px;border:1px solid color-mix(in srgb,currentColor 15%,transparent);border-radius:6px}
.review-stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,150px),1fr));gap:12px}
.review-stats>div{display:grid;gap:5px;padding:16px;border:1px solid color-mix(in srgb,currentColor 18%,transparent);border-radius:6px}
.review-stats strong{font-size:1.8em;color:var(--accent);line-height:1}
.review-row{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,2fr) auto;gap:12px;align-items:center;border-bottom:1px solid color-mix(in srgb,currentColor 15%,transparent);padding:10px 0}
.confirm-line{padding:14px;border:1px solid color-mix(in srgb,currentColor 25%,transparent);border-radius:6px}
.retry-panel{border-top:1px solid color-mix(in srgb,currentColor 18%,transparent);padding:12px 0}.retry-panel fieldset{border:0;padding:0}
.notice{padding:12px;border-inline-start:3px solid currentColor;background:color-mix(in srgb,currentColor 5%,transparent)}
.success-notice{border-color:var(--accent)}
@media(max-width:680px){
  .remote-source-columns{display:none}
  .remote-source-row{grid-template-columns:minmax(0,1fr);gap:4px}
  .wizard-steps{grid-template-columns:repeat(2,minmax(0,1fr))}
  .tree-columns,.catalog-columns{display:none}
  .tree-row,.catalog-row{grid-template-columns:minmax(0,1fr) auto;gap:6px}
  .tree-source,.catalog-row>span:first-child{grid-column:1/-1}
  .catalog-row>span:nth-child(3){grid-column:1}
  .catalog-row>button{grid-column:2;grid-row:2/4}
  .editor-controls,.review-row,.product-row{grid-template-columns:minmax(0,1fr)}
  .review-stats{gap:5px}.review-stats>div{padding:10px}
  .wizard-actions button{padding:8px}
}
.duplicate-panel{min-width:0;overflow-wrap:anywhere}
.duplicate-columns,.duplicate-row{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1.3fr) minmax(110px,.55fr);gap:10px;align-items:start;padding:9px 0}
.duplicate-columns{font-size:.85em;opacity:.8}
.duplicate-row{border-top:1px solid color-mix(in srgb,currentColor 18%,transparent)}
.duplicate-local,.duplicate-conflict{display:grid;gap:4px;min-width:0}
.duplicate-local select{width:100%;min-width:0}
.duplicate-conflict{padding:7px 0;border-bottom:1px solid color-mix(in srgb,currentColor 16%,transparent)}
@media(max-width:640px){.duplicate-columns{display:none}.duplicate-row{grid-template-columns:minmax(0,1fr);gap:6px}.duplicate-local select{max-width:100%}}
</style>
