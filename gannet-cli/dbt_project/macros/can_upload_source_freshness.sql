{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro can_upload_source_freshness(invocation_id, days_back=14) %}
    {% set counter_query %}
        with invocations as (
            select invocation_id
            from {{ ref("dbt_source_freshness_results", package="gannet") }}
            where {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('generated_at'), gannet.gn_current_timestamp(), 'day') }} < {{ days_back }}
        )
        select count(*) as {{ gannet.escape_reserved_keywords('count') }}
        from invocations
        where invocation_id = {{ gannet.gn_quote(invocation_id) }}
    {% endset %}

    {% set records_count = gannet.result_value(counter_query) %}

    {% if records_count == 0 %}
        {% do return(true) %}
    {% endif %}
    {% do return(none) %}
{% endmacro %}
