{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro get_nodes_depends_on_nodes(exclude_gannet=false) %}
    {% set exposures_relation = ref('gannet', 'dbt_exposures') %}

    {% set models_depends_on_nodes_query %}
        select
            unique_id,
            null as depends_on_nodes,
            null as materialization,
            'seed' as type
        from {{ ref('gannet', 'dbt_seeds') }}
        union all
        select
            unique_id,
            depends_on_nodes,
            materialization,
            'snapshot' as type
        from {{ ref('gannet', 'dbt_snapshots') }}
        union all
        select
            unique_id,
            depends_on_nodes,
            materialization,
            'model' as type
        from {{ ref('gannet', 'dbt_models') }}
        {% if exclude_gannet %}
            where package_name != 'gannet'
        {% endif %}
        union all
        select
            unique_id,
            null as depends_on_nodes,
            null as materialization,
            'source' as type
        from {{ ref('gannet', 'dbt_sources') }}
        union all
        select
            unique_id,
            depends_on_nodes,
            null as materialization,
            'exposure' as type
        from {{ exposures_relation }}
    {% endset %}

    {% set models_depends_on_agate = run_query(models_depends_on_nodes_query) %}
    {% do return(gannet.agate_to_dicts(models_depends_on_agate)) %}
{% endmacro %}
